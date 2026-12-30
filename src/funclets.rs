// The MSVC ABI uses stack storage for a thrown int. Copy it to guest
// heap storage before unwinding can invalidate the throwing frame.
// Translate a flat, single-handler funclet graph to the same internal
// exception operations as the Itanium frontend.
fn msvc_edges(input: &str) -> Parsed<String> {
    use std::fmt::Write;
    let fail = || "unsupported MSVC funclet layout".to_string();
    if input.contains("@_ZTI")
        || input.contains("%remelt.eh.")
        || input.contains("@remelt.eh.")
        || input.contains("@__cxa_")
    {
        return Err(fail());
    }
    let mut attributes = BTreeMap::new();
    let mut noreturn = BTreeSet::new();
    for group in input
        .lines()
        .filter_map(|line| line.trim().strip_prefix("attributes #"))
    {
        let (number, items) = group.split_once(" = { ").ok_or_else(fail)?;
        if items == "noreturn }" && !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
        {
            noreturn.insert(number);
        }
        let nounwind = items
            .split('"')
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .any(|s| s == "nounwind");
        if attributes.insert(number, nounwind).is_some() || attributes.len() > 16384 {
            return Err(fail());
        }
    }
    let mut out = String::with_capacity(input.len());
    let mut descriptor: std::collections::BTreeSet<_> = include_str!("msvc-int.ll")
        .lines()
        .filter(|s| !s.is_empty())
        .collect();
    let mut windows = false;
    let mut handler = false;
    let mut switch = None;
    let mut pad = None;
    let mut label = "";
    let mut slots = BTreeMap::new();
    let mut catch_object = None;
    // Do not let a token become an ordinary aggregate value after
    // normalization. Each supported token has exactly one consumer.
    let mut references = BTreeMap::<&str, usize>::new();
    let mut tokens = Vec::new();
    let mut throw_decl = false;
    let mut personality_decl = false;
    let mut lines = input
        .lines()
        .map(|l| strip_comment(l).trim())
        .filter(|l| !l.is_empty())
        .enumerate();
    while let Some((index, line)) = lines.next() {
        if line.len() > 65536 || index > MODULE_LINES * 2 || out.len() > 16 * 1024 * 1024 {
            return Err(fail());
        }
        if descriptor.remove(line) {
            continue;
        }
        if let Some(version) = line
            .strip_prefix("target triple = \"x86_64-pc-windows-msvc")
            .and_then(|s| s.strip_suffix('"'))
        {
            windows = version.bytes().all(|b| b.is_ascii_digit() || b == b'.');
        }
        if let Some(decl) = line.strip_prefix("declare ") {
            let decl = decl.strip_prefix("dso_local ").unwrap_or(decl);
            let decl = decl.strip_suffix(" local_unnamed_addr").unwrap_or(decl);
            if decl.contains("@_CxxThrowException(") {
                if throw_decl || decl != "void @_CxxThrowException(ptr, ptr)" {
                    return Err(fail());
                }
                throw_decl = true;
            }
            if decl.contains("@__CxxFrameHandler3(") {
                if personality_decl || decl != "i32 @__CxxFrameHandler3(...)" {
                    return Err(fail());
                }
                personality_decl = true;
            }
        }
        if line.starts_with("define ") {
            handler = line.ends_with("personality ptr @__CxxFrameHandler3 {");
            if line.contains("personality ") && !handler || line.contains("@_CxxThrowException(") {
                return Err(fail());
            }
            slots.clear();
            label = "";
        }
        if line == "}" {
            if switch.is_some()
                || pad.is_some()
                || tokens
                    .drain(..)
                    .any(|name: &str| references.get(name) != Some(&2))
            {
                return Err(fail());
            }
            references.clear();
            handler = false;
        }
        if handler {
            // A destructor may reference its enclosing cleanup token
            // in a checked bundle as well as the final cleanupret.
            // The bundle on a rethrow is itself the final token use.
            let plain = if line.starts_with("call void @\"??1") {
                line.split_once(" [ \"funclet\"(token ")
                    .map_or(line, |(call, _)| call)
            } else {
                line
            };
            for word in plain.split('%').skip(1) {
                let end = word
                    .bytes()
                    .position(|b| !b.is_ascii_alphanumeric() && !b"-.$_".contains(&b))
                    .unwrap_or(word.len());
                *references.entry(&word[..end]).or_default() += 1;
            }
            if references.len() > 32768 {
                return Err(fail());
            }
        }
        if let Some(name) = line.strip_suffix(':') {
            if pad.is_some() {
                return Err(fail());
            }
            label = name;
        }
        let (lhs, rhs) = line.split_once(" = ").unwrap_or(("", line));
        if matches!(
            rhs.split_whitespace().next(),
            Some("catchpad" | "catchswitch" | "cleanuppad")
        ) {
            let name = lhs
                .strip_prefix('%')
                .filter(|name| valid_name(name))
                .ok_or_else(fail)?;
            tokens.push(name);
        }
        if handler && let Some(ty) = rhs.strip_prefix("alloca ") {
            let ty = ty.split(',').next().unwrap_or_default();
            if matches!(ty, "ptr" | "i32") {
                slots.insert(lhs, ty);
            }
        }
        let temp = format!("%remelt.eh.{index}");
        if line.starts_with("call void @\"??1")
            || line.starts_with("define linkonce_odr dso_local void @\"??1")
        {
            writeln!(out, "{}", msvc_destructor(line, pad, &attributes)?).unwrap();
            continue;
        }
        // Both a rethrow and a replacement terminate the catchpad.
        // Its funclet bundle must name exactly that token.
        let mut replaced = None;
        let line = if pad.is_some() && line.starts_with("call void @_CxxThrowException(") {
            let (call, token) = line
                .strip_suffix(") ]")
                .and_then(|s| s.split_once(" [ \"funclet\"(token "))
                .ok_or_else(fail)?;
            let (payload, group) = call.split_once(") #").ok_or_else(fail)?;
            if !noreturn.contains(group) || pad.take() != Some((token, true)) {
                return Err(fail());
            }
            let object = catch_object.take().ok_or_else(fail)?;
            if payload == "call void @_CxxThrowException(ptr null, ptr null" {
                // A bare throw retains the original object and its writes.
                if lines.next().map(|(_, line)| line) != Some("unreachable") {
                    return Err(fail());
                }
                writeln!(out, "\x01raise ptr {object}").unwrap();
                continue;
            }
            replaced = Some(object);
            call
        } else {
            line
        };
        if pad.is_some()
            && matches!(
                rhs.split_whitespace().next(),
                Some("call" | "tail" | "notail" | "invoke" | "callbr")
            )
        {
            return Err(fail());
        }
        if line.starts_with("call void @_CxxThrowException(")
            || line.starts_with("invoke void @_CxxThrowException(")
        {
            let (op, rest) = line.split_once(' ').ok_or_else(fail)?;
            let mut args = Cursor(exception_args(rest)?);
            let source = exception_argument(&mut args)?;
            args.expect(",")?;
            args.expect("ptr")?;
            args.attributes()?;
            args.expect("@_TI1H")?;
            args.end()?;
            if pad.is_some() {
                return Err(fail());
            }
            writeln!(out, "{temp}.value = load i32, ptr %{source}\n{temp} = \x01exception.alloc\nstore i32 {temp}.value, ptr {temp}").unwrap();
            if let Some(previous) = replaced {
                if slots.get(format!("%{source}").as_str()) != Some(&"i32") {
                    return Err(fail());
                }
                // Copy the replacement first. Releasing the old object
                // may compact heap slots, but cannot change the new ID.
                writeln!(out, "\x01exception.free ptr {previous}").unwrap();
            }
            writeln!(
                out,
                "{op} void @__cxa_throw(ptr {temp}, ptr @_ZTIi, ptr null)"
            )
            .unwrap();
        } else if let Some(target) = rhs
            .strip_prefix("catchswitch within none [label %")
            .and_then(|s| s.strip_suffix("] unwind to caller"))
        {
            if !handler || !valid_name(target) || switch.replace((lhs, target)).is_some() {
                return Err(fail());
            }
            writeln!(
                out,
                "{lhs} = landingpad {{ ptr, i32 }} catch ptr null\nbr label %{target}"
            )
            .unwrap();
        } else if let Some(rest) = rhs.strip_prefix("catchpad within ") {
            let (token, target) = switch.take().ok_or_else(fail)?;
            let (scope, args) = rest.split_once(" [").ok_or_else(fail)?;
            if target != label || scope != token || pad.replace((lhs, true)).is_some() {
                return Err(fail());
            }
            writeln!(out, "{lhs} = \x01catchpad").unwrap();
            writeln!(out, "{temp} = extractvalue {{ ptr, i32 }} {token}, 0").unwrap();
            if let Some(binding) = args.strip_prefix("ptr @\"??_R0H@8\", i32 ") {
                let (flags, dest) = binding
                    .strip_suffix(']')
                    .and_then(|s| s.split_once(", ptr "))
                    .ok_or_else(fail)?;
                match (flags, dest, slots.get(dest).copied()) {
                    // An unnamed handler needs no destination, even
                    // when the C++ catch declaration is a reference.
                    ("0" | "8", "null", _) => (),
                    ("0", _, Some("i32")) => {
                        writeln!(out,"{temp}.value = load i32, ptr {temp}\nstore i32 {temp}.value, ptr {dest}").unwrap();
                    }
                    ("8", _, Some("ptr")) => {
                        writeln!(out, "store ptr {temp}, ptr {dest}").unwrap();
                    }
                    _ => return Err(fail()),
                }
            } else if args != "ptr null, i32 64, ptr null]" {
                return Err(fail());
            }
            // A by-reference binding remains valid through the entire pad.
            catch_object = Some(temp);
        } else if let Some(rest) = line.strip_prefix("catchret from ") {
            let (token, next) = rest.split_once(" to label %").ok_or_else(fail)?;
            if pad.take() != Some((token, true)) || !valid_name(next) {
                return Err(fail());
            }
            let object = catch_object.take().ok_or_else(fail)?;
            writeln!(out, "\x01exception.free ptr {object}\nbr label %{next}").unwrap();
        } else if rhs == "cleanuppad within none []" {
            if !handler || pad.replace((lhs, false)).is_some() {
                return Err(fail());
            }
            writeln!(out, "{lhs} = landingpad {{ ptr, i32 }} cleanup").unwrap();
        } else if let Some(token) = line
            .strip_prefix("cleanupret from ")
            .and_then(|r| r.strip_suffix(" unwind to caller"))
        {
            if pad.take() != Some((token, false)) {
                return Err(fail());
            }
            writeln!(out, "resume {{ ptr, i32 }} {token}").unwrap();
        } else {
            if handler && (rhs.starts_with("landingpad ") || rhs.starts_with("resume ")) {
                return Err(fail());
            }
            writeln!(out, "{line}").unwrap();
        }
    }
    if !windows || !descriptor.is_empty() || !throw_decl || !personality_decl {
        return Err(fail());
    }
    // The complete MSVC descriptor was checked above.
    writeln!(out, "@_ZTIi = external constant ptr").unwrap();
    exception_edges(&out)
}

// Only the simple x64 complete-object destructor encoding is recognized.
// Both the local definition and each call must have a nounwind group.
fn msvc_destructor(
    line: &str,
    pad: Option<(&str, bool)>,
    attributes: &BTreeMap<&str, bool>,
) -> Parsed<String> {
    let fail = || "unsupported MSVC destructor".to_string();
    let line = match pad {
        Some((token, false)) => line
            .strip_suffix(&format!(" [ \"funclet\"(token {token}) ]"))
            .ok_or_else(fail)?,
        Some((_, true)) => return Err(fail()),
        None if !line.contains(" [ ") => line,
        None => return Err(fail()),
    };
    let (prefix, rest) = line.split_once("@\"??1").ok_or_else(fail)?;
    let (name, tail) = rest.split_once("@@QEAA@XZ\"(").ok_or_else(fail)?;
    if !valid_name(name) {
        return Err(fail());
    }
    let (params, suffix) = tail.rsplit_once(')').ok_or_else(fail)?;
    let mut args = Cursor(params);
    exception_argument(&mut args)?;
    args.end()?;
    let mut attrs = Cursor(suffix);
    if prefix.starts_with("define ") {
        attrs.take("unnamed_addr");
    }
    let group = attrs.name('#')?;
    if attributes.get(group) != Some(&true) {
        return Err(fail());
    }
    if prefix.starts_with("call ") {
        attrs.end()?;
    }
    Ok(format!("{prefix}@remelt.eh.drop.{name}({tail}"))
}
