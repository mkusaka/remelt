// Only exact, closed Itanium descriptors participate. Keep the original
// dispatch-only path for modules that never compare class identities.
fn class_tables(input: &str) -> Parsed<std::borrow::Cow<'_, str>> {
    use std::borrow::Cow;
    use std::fmt::Write;

    const ROOT: &str = "@_ZTVN10__cxxabiv117__class_type_infoE";
    const CHILD: &str = "@_ZTVN10__cxxabiv120__si_class_type_infoE";
    const EXTERNAL: &str = " = external global [0 x ptr]";
    const HEADER: &str = " = linkonce_odr dso_local constant ";
    let fail = || "unsupported C++ class metadata".to_string();
    if !input.contains(ROOT) && !input.contains(CHILD) {
        return Ok(Cow::Borrowed(input));
    }
    let lines = || input.lines().map(|line| strip_comment(line).trim());
    // ABI symbol text in comments or string literals is ordinary data.
    let has_child = lines().any(|line| line.strip_suffix(EXTERNAL) == Some(CHILD));
    if !has_child && !lines().any(|line| line.strip_suffix(EXTERNAL) == Some(ROOT)) {
        return Ok(Cow::Borrowed(input));
    }
    let mut descriptors = BTreeSet::new();
    let mut expected = BTreeSet::from([format!("{ROOT}{EXTERNAL}")]);
    if has_child {
        expected.insert(format!("{CHILD}{EXTERNAL}"));
    }
    let mut parents = BTreeMap::new();
    let mut tables = BTreeMap::new();
    let mut methods = BTreeSet::new();
    let mut linux = false;
    let mut inspect = false;
    let mut class_values = BTreeMap::new();
    for line in lines() {
        if line.len() > 65536 {
            return Err(fail());
        }
        if matches!(
            line,
            r#"target triple = "x86_64-pc-linux-gnu""#
                | r#"target triple = "x86_64-unknown-linux-gnu""#
        ) {
            linux = true;
        }
        if let Some((_, name)) = line.strip_prefix("define ").and_then(|s| s.split_once('@'))
            && let Some((name, _)) = name.split_once('(')
            && name.starts_with("_ZN")
        {
            methods.insert(name);
        }
        if !inspect && dynamic_type_comparison(line, &mut class_values) {
            inspect = true;
        }
        if !line.starts_with("@_ZT") {
            if line.contains("@_ZTI") || line.contains("@_ZTS") {
                // Clang may compare the descriptor itself or compare the
                // name pointer and fall back to strcmp (libstdc++).
                let compare = line.contains(" = icmp eq ptr ") || line.contains(" = icmp ne ptr ");
                let names = line.contains("call i32 @strcmp(") && !line.contains("@_ZTI");
                if !line.starts_with('%') || !(compare || names) {
                    return Err(fail());
                }
                inspect = true;
            }
            continue;
        }
        let (name, _) = line.split_once(" = ").ok_or_else(fail)?;
        if name.starts_with("@_ZTV") && name != ROOT && name != CHILD {
            let code = &name[5..];
            if !enum_type_name(code) || tables.len() >= 256 {
                return Err(fail());
            }
            let (_, slots) = line
                .split_once(&format!("ptr null, ptr @_ZTI{code}, "))
                .ok_or_else(fail)?;
            let slots = slots
                .strip_suffix("] }, comdat, align 8")
                .ok_or_else(fail)?;
            let n = slots.split(", ").count();
            let size = n + 2;
            if n > 256
                || line
                    != format!(
                        "{name} = linkonce_odr dso_local unnamed_addr constant {{ [{size} x ptr] }} {{ [{size} x ptr] [ptr null, ptr @_ZTI{code}, {slots}] }}, comdat, align 8"
                    )
                || tables.insert(code, (n, slots)).is_some()
            {
                return Err(fail());
            }
            continue;
        }
        if descriptors.len() >= 1024 || !descriptors.insert(line) {
            return Err(fail());
        }
        let Some(code) = name.strip_prefix("@_ZTI") else {
            continue;
        };
        if !enum_type_name(code) {
            return Err(fail());
        }
        expected.insert(format!(
            r#"@_ZTS{code}{HEADER}[{} x i8] c"{code}\00", comdat, align 1"#,
            code.len() + 1
        ));
        let parent = if line.contains(CHILD) {
            if !has_child {
                return Err(fail());
            }
            let base = line
                .rsplit_once("ptr @_ZTI")
                .and_then(|(_, s)| s.strip_suffix(" }, comdat, align 8"))
                .ok_or_else(fail)?;
            if !enum_type_name(base) {
                return Err(fail());
            }
            expected.insert(format!("{name}{HEADER}{{ ptr, ptr, ptr }} {{ ptr getelementptr inbounds (ptr, ptr {CHILD}, i64 2), ptr @_ZTS{code}, ptr @_ZTI{base} }}, comdat, align 8"));
            Some(base)
        } else {
            expected.insert(format!("{name}{HEADER}{{ ptr, ptr }} {{ ptr getelementptr inbounds (ptr, ptr {ROOT}, i64 2), ptr @_ZTS{code} }}, comdat, align 8"));
            None
        };
        if parents.insert(code, parent).is_some() {
            return Err(fail());
        }
    }
    if !linux
        || tables.is_empty()
        || !expected
            .iter()
            .map(String::as_str)
            .eq(descriptors.iter().copied())
    {
        return Err(fail());
    }
    // Follow each single-parent chain to a root or a previously checked
    // chain. A missing parent or cycle invalidates the complete metadata,
    // even when none of the instantiated tables directly names that type.
    let mut resolved = BTreeSet::new();
    for &name in parents.keys() {
        let mut path = BTreeSet::new();
        let mut current = name;
        while !resolved.contains(current) {
            if !path.insert(current) {
                return Err(fail());
            }
            let Some(parent) = *parents.get(current).ok_or_else(fail)? else {
                break;
            };
            current = parent;
        }
        resolved.extend(path);
    }
    for (code, (_, slots)) in &tables {
        if !parents.contains_key(code)
            || !slots.split(", ").all(|entry| {
                entry
                    .strip_prefix("ptr @")
                    .is_some_and(|f| valid_name(f) && methods.contains(f))
            })
        {
            return Err(fail());
        }
    }
    let mut out = String::with_capacity(input.len());
    for line in lines() {
        if descriptors.contains(line) {
            if !inspect {
                out.push('\n');
            } else if let Some(name) = line.strip_suffix(EXTERNAL) {
                // Distinct guest identities for the two ABI address points.
                // No external ABI vtable byte may be read or called.
                writeln!(
                    out,
                    "{name} = private constant [0 x i8] zeroinitializer, align 8"
                )
                .unwrap();
            } else if let Some((name, _)) = line.split_once(HEADER) {
                if let Some(code) = name.strip_prefix("@_ZTI") {
                    match parents[code] {
                        None => writeln!(out,"{name} = private constant [2 x ptr] [ptr {ROOT}, ptr @_ZTS{code}], align 8"),
                        Some(base) => writeln!(out,"{name} = private constant [3 x ptr] [ptr {CHILD}, ptr @_ZTS{code}, ptr @_ZTI{base}], align 8"),
                    }.unwrap();
                } else {
                    writeln!(out, "{}", line.replace(HEADER, " = private constant ")).unwrap();
                }
            } else {
                return Err(fail());
            }
        } else if let Some((code, _)) = line.strip_prefix("@_ZTV").and_then(|s| s.split_once(" = "))
        {
            let (n, slots) = tables.get(code).ok_or_else(fail)?;
            if inspect {
                writeln!(out,"@_ZTV{code} = private constant [{} x ptr] [ptr null, ptr @_ZTI{code}, {slots}], align 8",n+2).unwrap();
            } else {
                writeln!(
                    out,
                    "@_ZTV{code} = private constant [{n} x ptr] [{slots}], align 8"
                )
                .unwrap();
            }
        } else if line.contains("ptrtoint")
            || line.contains("ptrtoaddr")
            || line.contains("inttoptr")
            || line.contains("@__dynamic_cast")
        {
            return Err(fail());
        } else if let Some((_, tail)) = line.split_once("@_ZTV") {
            let (code, _) = tail.split_once(',').ok_or_else(fail)?;
            let (n, _) = tables.get(code).ok_or_else(fail)?;
            let prefix = format!(
                "store ptr getelementptr inbounds inrange(-16, {}) (i8, ptr @_ZTV{code}, i64 16), ptr %",
                n * 8
            );
            let rest = line.strip_prefix(&prefix).ok_or_else(fail)?;
            if rest.contains('@') {
                return Err(fail());
            }
            if inspect {
                writeln!(out, "{line}").unwrap();
            } else {
                writeln!(out, "store ptr @_ZTV{code}, ptr %{rest}").unwrap();
            }
        } else {
            writeln!(out, "{line}").unwrap();
        }
    }
    Ok(Cow::Owned(out))
}

// A comparison of two dynamic types has no reference to a named
// descriptor. Track Clang's pointer loads within each function. These
// facts only select the table representation. Every instruction is still
// parsed, validated and executed with its original pointer and fuel checks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ClassPointer {
    Vptr,
    InfoSlot,
    Info,
    NameSlot,
    Name,
}

fn dynamic_type_comparison<'a>(
    line: &'a str,
    values: &mut BTreeMap<&'a str, ClassPointer>,
) -> bool {
    use ClassPointer::*;
    if line.starts_with("define ") || line == "}" {
        values.clear();
    }
    let Some((dst, rhs)) = line.split_once(" = ") else {
        return false;
    };
    if !dst.starts_with('%') || values.len() >= FUNCTION_LINES {
        return false;
    }
    let first = |s: &'a str| s.split(',').next().unwrap_or_default();
    if let Some(src) = rhs.strip_prefix("load ptr, ptr ") {
        let kind = match values.get(first(src)) {
            Some(InfoSlot) => Info,
            Some(NameSlot) => Name,
            _ => Vptr,
        };
        values.insert(dst, kind);
    } else if let Some(args) = rhs.strip_prefix("getelementptr inbounds i8, ptr ")
        && let Some((base, offset)) = args.split_once(", i64 ")
    {
        match (values.get(base), first(offset)) {
            (Some(Vptr), "-8") => {
                values.insert(dst, InfoSlot);
            }
            (Some(Info), "8") => {
                values.insert(dst, NameSlot);
            }
            _ => {}
        }
    } else if let Some(args) = rhs
        .strip_prefix("icmp eq ptr ")
        .or_else(|| rhs.strip_prefix("icmp ne ptr "))
        && let Some((left, right)) = args.split_once(", ")
    {
        let kind = values.get(left);
        return matches!(kind, Some(Info | Name)) && kind == values.get(first(right));
    }
    false
}
