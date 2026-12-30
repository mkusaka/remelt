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
    const PURE: &str = "declare void @__cxa_pure_virtual() unnamed_addr";
    let mut pure_declaration = false;
    let mut cast_declaration = None;
    let mut casts = BTreeSet::new();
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
        if line == PURE {
            if pure_declaration {
                return Err(fail());
            }
            pure_declaration = true;
            continue;
        }
        if line.contains("@__cxa_pure_virtual") && !line.starts_with("@_ZTV") {
            return Err(fail());
        }
        if line.contains("@__dynamic_cast") {
            if let Some(tail) = line.strip_prefix("declare ptr @__dynamic_cast(ptr, ptr, ptr, i64)")
            {
                if !(tail.is_empty()
                    || tail
                        .strip_prefix(" local_unnamed_addr #")
                        .or_else(|| tail.strip_prefix(" #"))
                        .is_some_and(|n| n.parse::<u32>().is_ok()))
                    || cast_declaration.replace(line).is_some()
                {
                    return Err(fail());
                }
            } else {
                casts.insert(class_cast_call(line).ok_or_else(fail)?);
                if casts.len() > 1024 {
                    return Err(fail());
                }
                inspect = true;
            }
            continue;
        }
        if line.starts_with('%') && line.contains("@_ZTV") {
            inspect = true;
        }
        if !inspect && observes_class_header(line, &mut class_values) {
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
    if cast_declaration.is_some() == casts.is_empty()
        || casts.iter().any(|&(source, target, hint)| match hint {
            CastHint::Zero => !class_downcast(&parents, source, target),
            CastHint::Unrelated => {
                !parents.contains_key(source)
                    || !parents.contains_key(target)
                    || source == target
                    || class_downcast(&parents, source, target)
                    || class_downcast(&parents, target, source)
            }
        })
    {
        return Err(fail());
    }
    let mut pure_slot = false;
    for (code, (_, slots)) in &tables {
        if !parents.contains_key(code)
            || !slots.split(", ").all(|entry| {
                if entry == "ptr @__cxa_pure_virtual" {
                    pure_slot = true;
                    return true;
                }
                entry
                    .strip_prefix("ptr @")
                    .is_some_and(|f| valid_name(f) && methods.contains(f))
            })
        {
            return Err(fail());
        }
    }
    if pure_slot != pure_declaration {
        return Err(fail());
    }
    let mut out = String::with_capacity(input.len());
    for line in lines() {
        if line == PURE {
            // Calling a pure method during construction has no defined
            // result. Keep a distinct function identity and always trap.
            out.push_str("define void @__cxa_pure_virtual() {\nunreachable\n}\n");
        } else if Some(line) == cast_declaration {
            out.push('\n');
        } else if descriptors.contains(line) {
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
        {
            return Err(fail());
        } else if let Some((_, tail)) = line.split_once("@_ZTV") {
            let (code, _) = tail.split_once(',').ok_or_else(fail)?;
            let (n, _) = tables.get(code).ok_or_else(fail)?;
            let point = format!(
                "getelementptr inbounds inrange(-16, {}) (i8, ptr @_ZTV{code}, i64 16)",
                n * 8
            );
            // For a final target Clang compares vptrs instead of calling the ABI helper.
            if let Some((_, rhs)) = line.strip_prefix('%').and_then(|s| s.split_once(" = "))
                && let Some(args) = rhs
                    .strip_prefix("icmp eq ptr %")
                    .or_else(|| rhs.strip_prefix("icmp ne ptr %"))
                && let Some((var, operand)) = args.split_once(", ")
                && valid_name(var)
                && operand == point
            {
                writeln!(out, "{line}").unwrap();
                continue;
            }
            let prefix = format!("store ptr {point}, ptr %");
            let rest = if let Some(rest) = line.strip_prefix(&prefix) {
                rest
            } else {
                // At -O0 the same byte-16 address point is expressed as
                // the third pointer within the table's single array.
                let typed = format!(
                    "store ptr getelementptr inbounds inrange(-16, {}) ({{ [{} x ptr] }}, ptr @_ZTV{code}, i32 0, i32 0, i32 2), ptr %",
                    n * 8,
                    n + 2
                );
                line.strip_prefix(&typed).ok_or_else(fail)?
            };
            if rest.contains('@') {
                return Err(fail());
            }
            if inspect {
                writeln!(out, "{prefix}{rest}").unwrap();
            } else {
                writeln!(out, "store ptr @_ZTV{code}, ptr %{rest}").unwrap();
            }
        } else {
            writeln!(out, "{line}").unwrap();
        }
    }
    if cast_declaration.is_some() {
        if !has_child {
            // The helper tests the derived-class marker even in a
            // forest of unrelated roots. No descriptor uses it here.
            writeln!(
                out,
                "{CHILD} = private constant [0 x i8] zeroinitializer, align 8"
            )
            .unwrap();
        }
        out.push_str(include_str!("class-cast.ll"));
    }
    Ok(Cow::Owned(out))
}

// Dynamic type comparisons and void pointer casts do not name a
// descriptor. Track Clang's pointer loads within each function. These
// facts only select the table representation. Every instruction is still
// parsed, validated and executed with its original pointer and fuel checks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ClassPointer<'a> {
    Vptr(&'a str),
    TopSlot(&'a str),
    TopOffset(&'a str),
    InfoSlot,
    Info,
    NameSlot,
    Name,
}

fn observes_class_header<'a>(
    line: &'a str,
    values: &mut BTreeMap<&'a str, ClassPointer<'a>>,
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
            _ => Vptr(first(src)),
        };
        values.insert(dst, kind);
    } else if let Some(src) = rhs.strip_prefix("load i64, ptr ")
        && let Some(TopSlot(object)) = values.get(first(src)).copied()
    {
        values.insert(dst, TopOffset(object));
    } else if let Some(args) = rhs.strip_prefix("getelementptr inbounds ptr, ptr ")
        && let Some((base, offset)) = args.split_once(", i64 ")
        && first(offset) == "-1"
        && matches!(values.get(base), Some(Vptr(_)))
    {
        values.insert(dst, InfoSlot);
    } else if let Some(args) = rhs.strip_prefix("getelementptr inbounds i64, ptr ")
        && let Some((base, offset)) = args.split_once(", i64 ")
        && first(offset) == "-2"
        && let Some(Vptr(object)) = values.get(base).copied()
    {
        values.insert(dst, TopSlot(object));
    } else if let Some(args) = rhs.strip_prefix("getelementptr inbounds i8, ptr ")
        && let Some((base, offset)) = args.split_once(", i64 ")
    {
        if values.get(first(offset)) == Some(&TopOffset(base)) {
            return true;
        }
        match (values.get(base).copied(), first(offset)) {
            (Some(Vptr(object)), "-16") => {
                values.insert(dst, TopSlot(object));
            }
            (Some(Vptr(_)), "-8") => {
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

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum CastHint {
    Zero,
    Unrelated,
}

// Both descriptor operands must be constants. Check the ABI hint
// against the complete single-inheritance forest before lowering.
fn class_cast_call(line: &str) -> Option<(&str, &str, CastHint)> {
    let (_, rhs) = line.strip_prefix('%')?.split_once(" = ")?;
    let rhs = rhs.strip_prefix("tail ").unwrap_or(rhs);
    let mut args = Cursor(rhs.strip_prefix("call ptr @__dynamic_cast(")?);
    args.expect("ptr").ok()?;
    args.take("nonnull");
    args.name('%').ok()?;
    let mut descriptor = || {
        args.expect(",").ok()?;
        args.expect("ptr").ok()?;
        args.take("nonnull");
        args.name('@').ok()?.strip_prefix("_ZTI")
    };
    let source = descriptor()?;
    let target = descriptor()?;
    args.expect(",").ok()?;
    args.expect("i64").ok()?;
    let hint = if args.take("-2") {
        CastHint::Unrelated
    } else {
        args.expect("0").ok()?;
        CastHint::Zero
    };
    args.expect(")").ok()?;
    if !args.0.trim().is_empty() {
        args.name('#').ok()?.parse::<u32>().ok()?;
        args.end().ok()?;
    }
    Some((source, target, hint))
}

// The class graph is already validated as a forest before this check.
fn class_downcast<'a>(
    parents: &BTreeMap<&str, Option<&'a str>>,
    base: &str,
    mut derived: &'a str,
) -> bool {
    while let Some(Some(parent)) = parents.get(derived) {
        if *parent == base {
            return true;
        }
        derived = parent;
    }
    false
}
