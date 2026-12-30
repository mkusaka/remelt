// Clang's enum type_info records identify the type, not the storage
// width. Only accept a named, complete descriptor and a direct integer
// store into the allocation passed to __cxa_throw.
#[derive(Default)]
struct EnumExceptions<'a> {
    metadata: BTreeSet<&'a str>,
    names: BTreeSet<&'a str>,
    slots: BTreeMap<&'a str, (u8, bool)>,
}

// Accept source-name components only. Keep the complete encoded
// name as the identity, including every enclosing namespace.
fn enum_type_name(code: &str) -> bool {
    if code.len() > 240 {
        return false;
    }
    let nested = code.starts_with('N');
    let mut rest = if nested {
        let Some(components) = code.strip_prefix('N').and_then(|s| s.strip_suffix('E')) else {
            return false;
        };
        components
    } else {
        code
    };
    let mut count = 0;
    while !rest.is_empty() {
        count += 1;
        if count > 8 || rest.starts_with('0') {
            return false;
        }
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let Ok(size) = rest[..digits].parse::<usize>() else {
            return false;
        };
        let Some((name, tail)) = rest[digits..].split_at_checked(size) else {
            return false;
        };
        if size > 128
            || name.starts_with("_GLOBAL__N_")
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return false;
        }
        rest = tail;
    }
    if nested { count >= 2 } else { count == 1 }
}

impl<'a> EnumExceptions<'a> {
    fn parse(input: &'a str, types: &mut ExceptionTypes<'a>) -> Parsed<Self> {
        const VTABLE: &str = "@_ZTVN10__cxxabiv116__enum_type_infoE";
        let mut info = Self::default();
        if !input.contains(VTABLE) {
            return Ok(info);
        }
        let fail = || "unsupported enum exception descriptor".to_string();
        for line in input.lines().map(|s| strip_comment(s).trim()) {
            let Some((symbol, body)) = line.split_once(" = ") else {
                continue;
            };
            if symbol.starts_with("@_ZTI") && body != "external constant ptr" {
                if !info.names.insert(symbol) {
                    return Err(fail());
                }
            } else if symbol != VTABLE
                && !symbol.starts_with("@_ZTS")
                && !symbol.starts_with("$_ZTS")
                && !symbol.starts_with("$_ZTI")
            {
                continue;
            }
            // One vtable and four declarations for each possible enum.
            if info.metadata.len() >= 57 || !info.metadata.insert(line) {
                return Err(fail());
            }
        }
        let mut expected = BTreeSet::from([format!("{VTABLE} = external global [0 x ptr]")]);
        for &symbol in &info.names {
            let code = symbol.strip_prefix("@_ZTI").ok_or_else(fail)?;
            if !enum_type_name(code) {
                return Err(fail());
            }
            expected.insert(format!("$_ZTS{code} = comdat any"));
            expected.insert(format!("$_ZTI{code} = comdat any"));
            expected.insert(format!(r#"@_ZTS{code} = linkonce_odr dso_local constant [{} x i8] c"{code}\00", comdat, align 1"#, code.len()+1));
            expected.insert(format!("{symbol} = linkonce_odr dso_local constant {{ ptr, ptr }} {{ ptr getelementptr inbounds (ptr, ptr {VTABLE}, i64 2), ptr @_ZTS{code} }}, comdat, align 8"));
            // Never reuse a declared scalar's tag. Tag 15 is reserved
            // for the by-value pointer adjustment in catch_value.
            let tag = (1..=14)
                .find(|id| types.values().all(|(used, _)| used != id))
                .ok_or("too many exception descriptors")?;
            if types.insert(symbol, (tag, 0)).is_some() {
                return Err(fail());
            }
        }
        if info.names.is_empty()
            || !expected
                .iter()
                .map(String::as_str)
                .eq(info.metadata.iter().copied())
        {
            return Err(fail());
        }
        Ok(info)
    }

    fn observe_store(&mut self, line: &str) {
        let Some((value, address)) = line
            .strip_prefix("store ")
            .and_then(|s| s.split_once(", ptr %"))
        else {
            return;
        };
        let object = address.split(',').next().unwrap_or_default();
        if let Some((bytes, stored)) = self.slots.get_mut(object) {
            let width = match value.split_whitespace().next() {
                Some("i8") => 1,
                Some("i16") => 2,
                Some("i32") => 4,
                Some("i64") => 8,
                _ => 0,
            };
            *stored = *bytes == width;
        }
    }
}
