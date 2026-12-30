// The MSVC ABI uses stack storage for a thrown int. Copy it to guest
// heap storage before unwinding can invalidate the throwing frame.
// Translate a flat, single-handler funclet graph to the same internal
// exception operations as the Itanium frontend.
fn msvc_edges(input: &str) -> Parsed<String> {
    use std::fmt::Write;
    let fail = || "unsupported MSVC funclet layout".to_string();
    if input.contains("%remelt.eh.") || input.contains("@__cxa_") {
        return Err(fail());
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
    // Do not let a token become an ordinary aggregate value after
    // normalization. Each supported token has exactly one consumer.
    let mut references = BTreeMap::<&str, usize>::new();
    let mut tokens = Vec::new();
    let mut throw_decl = false;
    let mut personality_decl = false;
    let lines = input
        .lines()
        .map(|l| strip_comment(l).trim())
        .filter(|l| !l.is_empty());
    for (index, line) in lines.enumerate() {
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
            for word in line.split('%').skip(1) {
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
        let temp = format!("%remelt.eh.{index}");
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
            writeln!(out, "{temp}.value = load i32, ptr %{source}\n{temp} = \x01exception.alloc\nstore i32 {temp}.value, ptr {temp}\n{op} void @__cxa_throw(ptr {temp}, ptr @_ZTIi, ptr null)").unwrap();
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
            if let Some(dest) = args
                .strip_prefix("ptr @\"??_R0H@8\", i32 0, ptr %")
                .and_then(|a| a.strip_suffix(']'))
            {
                if !valid_name(dest) {
                    return Err(fail());
                }
                writeln!(
                    out,
                    "{temp}.value = load i32, ptr {temp}\nstore i32 {temp}.value, ptr %{dest}"
                )
                .unwrap();
            } else if args != "ptr null, i32 64, ptr null]" {
                return Err(fail());
            }
            writeln!(out, "\x01exception.free ptr {temp}").unwrap();
        } else if let Some(rest) = line.strip_prefix("catchret from ") {
            let (token, next) = rest.split_once(" to label %").ok_or_else(fail)?;
            if pad.take() != Some((token, true)) || !valid_name(next) {
                return Err(fail());
            }
            writeln!(out, "br label %{next}").unwrap();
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
    exception_edges(&out)
}
