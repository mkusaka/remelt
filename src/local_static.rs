// Recognize one closed Clang Itanium constant initializer. The guest has
// one thread per memory image. Between testing the first guard byte and
// publishing it there can be no callbacks, unwinding or alternate entry.
fn local_static(input: &str) -> Parsed<std::borrow::Cow<'_, str>> {
    use std::borrow::Cow;
    if !input.contains("@__cxa_guard_") {
        return Ok(Cow::Borrowed(input));
    }
    let lines: Vec<_> = input
        .lines()
        .map(|s| strip_comment(s).trim())
        .filter(|s| !s.is_empty())
        .take(MODULE_LINES * 2 + 1)
        .collect();
    if !lines
        .iter()
        .any(|s| s.contains("@__cxa_guard_") && !s.contains('"'))
    {
        return Ok(Cow::Borrowed(input));
    }
    static_region(&lines)
        .map(Cow::Owned)
        .ok_or_else(|| "unsupported C++ local static initializer".into())
}

fn static_region(lines: &[&str]) -> Option<String> {
    fn assign(line: &str) -> Option<(&str, &str)> {
        let (name, rhs) = line.split_once(" = ")?;
        valid_name(name.strip_prefix('%')?).then_some((name, rhs))
    }
    fn label(line: &str) -> Option<&str> {
        let name = line.strip_suffix(':')?;
        valid_name(name).then_some(name)
    }
    fn attributed(line: &str, prefix: &str) -> bool {
        line.strip_prefix(prefix)
            .and_then(|s| s.strip_prefix(" #"))
            .is_some_and(|n| n.parse::<u32>().is_ok())
    }
    fn call(line: &str) -> &str {
        line.strip_prefix("tail ").unwrap_or(line)
    }
    if lines.len() > MODULE_LINES * 2
        || lines
            .iter()
            .any(|s| s.len() > 65536 || s.contains("blockaddress") || s.contains("inttoptr"))
        || !lines.iter().any(|s| {
            matches!(
                *s,
                r#"target triple = "x86_64-pc-linux-gnu""#
                    | r#"target triple = "x86_64-unknown-linux-gnu""#
            )
        })
    {
        return None;
    }
    let start = lines
        .iter()
        .position(|s| s.contains(" = load atomic i8, ptr @_ZGVZ"))?;
    let rows = lines.get(start..start + 14)?;
    let (byte, load) = assign(rows[0])?;
    let code = load
        .strip_prefix("load atomic i8, ptr @_ZGVZ")?
        .strip_suffix(" acquire, align 8")?;
    if !valid_name(code) {
        return None;
    }
    let guard = format!("@_ZGVZ{code}");
    let object = format!("@_ZZ{code}");
    let (empty, test) = assign(rows[1])?;
    let slow = label(rows[3])?;
    let (acquired, acquire) = assign(rows[4])?;
    let (skip, check) = assign(rows[5])?;
    let init = label(rows[7])?;
    let value = rows[8].strip_prefix("store i32 ")?.split_once(',')?.0;
    int_literal(value, 32).ok()?;
    let (token, invariant) = assign(rows[9])?;
    let done = label(rows[12])?;
    let (_, read) = assign(rows[13])?;
    fn clean(s: &str) -> &str {
        s.split(", !").next().unwrap_or_default()
    }
    if test != format!("icmp eq i8 {byte}, 0")
        || clean(rows[2]) != format!("br i1 {empty}, label %{slow}, label %{done}")
        || !attributed(
            call(acquire),
            &format!("call i32 @__cxa_guard_acquire(ptr nonnull {guard})"),
        )
        || check != format!("icmp eq i32 {acquired}, 0")
        || rows[6] != format!("br i1 {skip}, label %{done}, label %{init}")
        || clean(rows[8]) != format!("store i32 {value}, ptr {object}, align 4")
        || call(invariant)
            != format!("call ptr @llvm.invariant.start.p0(i64 4, ptr nonnull {object})")
        || !attributed(
            call(rows[10]),
            &format!("call void @__cxa_guard_release(ptr nonnull {guard})"),
        )
        || rows[11] != format!("br label %{done}")
        || clean(read) != format!("load i32, ptr {object}, align 4")
    {
        return None;
    }
    // Count SSA and label uses in this function only. No incoming branch
    // may bypass the test or enter the initialization or join blocks.
    let begin = lines[..start]
        .iter()
        .rposition(|s| s.starts_with("define "))?;
    let end = lines[start..].iter().position(|s| *s == "}")? + start;
    let uses = |name: &str, edge: bool| {
        lines[begin..end]
            .iter()
            // Phi predecessors name an outgoing edge of this block.
            .filter(|line| !(edge && assign(line).is_some_and(|(_, rhs)| rhs.starts_with("phi "))))
            .flat_map(|line| {
                line.split(|c: char| !c.is_ascii_alphanumeric() && !"%_.$-".contains(c))
            })
            .filter(|s| *s == name)
            .count()
    };
    if uses(&format!("%{slow}"), true) != 1
        || uses(&format!("%{init}"), true) != 1
        || uses(&format!("%{done}"), true) != 3
        || uses(acquired, false) != 2
        || uses(token, false) != 1
    {
        return None;
    }
    let definition = |line: &str| lines.iter().position(|s| *s == line);
    let g = definition(&format!(
        "{guard} = linkonce_odr dso_local global i64 0, comdat, align 8"
    ))?;
    let o = definition(&format!(
        "{object} = linkonce_odr dso_local global i32 0, comdat, align 4"
    ))?;
    let decl = |prefix: &str| lines.iter().position(|s| attributed(s, prefix));
    let declarations = [
        decl("declare i32 @__cxa_guard_acquire(ptr) local_unnamed_addr")?,
        decl("declare void @__cxa_guard_release(ptr) local_unnamed_addr")?,
        decl("declare ptr @llvm.invariant.start.p0(i64 immarg, ptr nocapture)")?,
    ];
    // All symbol references must belong to the verified definitions,
    // declarations and instructions. In particular, neither address escapes.
    if lines.iter().any(|s| {
        s.split_once(", !")
            .is_some_and(|(_, tail)| tail.contains('@'))
    }) {
        return None;
    }
    let count = |name: &str| lines.iter().map(|s| s.matches(name).count()).sum::<usize>();
    if count(&guard) != 4
        || count(&object) != 4
        || count("@__cxa_guard_") != 4
        || count("@llvm.invariant.start") != 2
    {
        return None;
    }
    let mut out = String::new();
    for (i, &s) in lines.iter().enumerate() {
        if i == g || i == o {
            out.push_str(
                &s.replace("linkonce_odr dso_local global", "private global")
                    .replace(", comdat,", ","),
            );
        } else if i == start + 4 {
            // The acquire edge implies the guard is zero. This block
            // cannot be interrupted by any other guest instruction.
            out.push_str(&format!("{acquired} = add i32 0, 1"));
        } else if i == start + 10 {
            out.push_str(&format!("store atomic i8 1, ptr {guard} release, align 8"));
        } else if i != start + 9 && !declarations.contains(&i) {
            out.push_str(s);
        }
        out.push('\n');
    }
    Some(out)
}
