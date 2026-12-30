// Closed guest functions have no unwind result. Normalize only Clang's C
// cleanup layout with an exceptional suffix and a local direct callee.
// Keep all normal edges in the ordinary validator, including PHI checks.
fn normal_edges(input: &str) -> Parsed<std::borrow::Cow<'_, str>> {
    use std::borrow::Cow;
    if !input.contains("personality ptr @__gcc_personality_v0") {
        return Ok(Cow::Borrowed(input));
    }
    let locals = input
        .lines()
        .filter_map(|s| {
            let s = strip_comment(s).trim();
            if !s.starts_with("define ") {
                return None;
            }
            header(s).ok().map(|sig| sig.name)
        })
        .collect::<std::collections::BTreeSet<_>>();
    let mut output = String::with_capacity(input.len());
    let mut body = Vec::new();
    let mut inside = false;
    for raw in input.lines() {
        if raw.len() > 65536 {
            return Err("line too long".into());
        }
        let line = strip_comment(raw).trim();
        if inside {
            if line == "}" {
                cleanup_body(&mut output, &body, &locals)?;
                body.clear();
                inside = false;
            } else {
                if body.len() >= FUNCTION_LINES {
                    return Err("too many cleanup lines".into());
                }
                body.push(line);
                continue;
            }
        } else if line.starts_with("define ")
            && line.ends_with("personality ptr @__gcc_personality_v0 {")
        {
            inside = true;
        }
        output.push_str(raw);
        output.push('\n');
    }
    if inside {
        return Err("unterminated cleanup function".into());
    }
    Ok(Cow::Owned(output))
}

fn cleanup_body(
    output: &mut String,
    lines: &[&str],
    locals: &std::collections::BTreeSet<&str>,
) -> Parsed<()> {
    let fail = || "unsupported C cleanup control flow".to_string();
    let mut labels = BTreeMap::new();
    for (i, &s) in lines.iter().enumerate() {
        if let Some(name) = s.strip_suffix(':')
            && (!valid_name(name) || labels.insert(name, i).is_some())
        {
            return Err(fail());
        }
    }
    let mut cutoff = lines.len();
    let mut i = 0;
    while i < cutoff {
        let s = lines[i];
        let op = s.split_once(" = ").map_or(s, |(_, rhs)| rhs);
        if let Some(call) = op.strip_prefix("invoke ") {
            let (target, _) = call.split_once('(').ok_or_else(fail)?;
            let (_, name) = target.rsplit_once('@').ok_or_else(fail)?;
            if !locals.contains(name) {
                return Err(fail());
            }
            let (call, next) = if let Some(pair) = call.split_once(" to label %") {
                pair
            } else {
                i += 1;
                let next = lines
                    .get(i)
                    .and_then(|l| l.strip_prefix("to label %"))
                    .ok_or_else(fail)?;
                (call, next)
            };
            let (normal, unwind) = next.split_once(" unwind label %").ok_or_else(fail)?;
            let unwind = unwind.split(", !").next().unwrap_or_default();
            let &dest = labels.get(unwind).ok_or_else(fail)?;
            let pad = lines
                .get(dest + 1)
                .and_then(|line| line.split_once(" = landingpad { ptr, i32 }"))
                .ok_or_else(fail)?;
            let cleanup = match pad.1.trim() {
                "" => lines.get(dest + 2) == Some(&"cleanup"),
                clause => clause == "cleanup",
            };
            if dest <= i || !cleanup {
                return Err(fail());
            }
            cutoff = cutoff.min(dest);
            if labels.get(normal).is_none_or(|n| *n >= cutoff) {
                return Err(fail());
            }
            output.push_str(&s[..s.len() - op.len()]);
            output.push_str("call ");
            output.push_str(call);
            output.push_str("\nbr label %");
            output.push_str(normal);
        } else {
            output.push_str(s);
        }
        output.push('\n');
        i += 1;
    }
    // Retain blank lines for the erased suffix. Compact invokes expand by
    // one line each, so diagnostics refer to the normalized representation.
    for _ in cutoff..lines.len() {
        output.push('\n');
    }
    Ok(())
}
