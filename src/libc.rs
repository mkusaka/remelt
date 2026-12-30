// Lower a fixed set of C library declarations to ordinary checked guest IR.
// Append after input definitions so their function IDs remain stable.
fn link_libc(input: &str, bodies: &mut Vec<Body<'_>>) -> Parsed<()> {
    if !input.contains("declare ") {
        return Ok(());
    }
    // Only exact C signatures participate. Unsupported declarations keep
    // their normal unresolved-call behavior, even for a known spelling.
    // Materialize allocator function tokens only for referenced hook tables.
    // The reserved opcode invokes the same checked guest heap as a direct call.
    const HOOKS: &str = "define ptr @malloc(i64 %n) {
entry:
  %a = \x01heap (i64 %n)
  ret ptr %a
}
define ptr @calloc(i64 %n, i64 %size) {
entry:
  %a = \x01heap (i64 %n, i64 %size)
  ret ptr %a
}
define ptr @realloc(ptr %p, i64 %n) {
entry:
  %a = \x01heap (ptr %p, i64 %n)
  ret ptr %a
}
define void @free(ptr %p) {
entry:
  \x01heap (ptr %p)
  ret void
}";
    let mut hooks = std::collections::BTreeSet::new();
    for row in input
        .lines()
        .map(str::trim_start)
        .filter(|s| s.starts_with('@'))
    {
        let Some((_, init)) = strip_comment(row).split_once('=') else {
            continue;
        };
        for part in init.split('"').step_by(2) {
            for symbol in part.split('@').skip(1) {
                let name = symbol
                    .split([',', ' ', ']', '}', '\t'])
                    .next()
                    .unwrap_or_default();
                if matches!(name, "malloc" | "calloc" | "free" | "realloc") {
                    hooks.insert(name);
                }
            }
        }
    }
    let mut needed = BTreeMap::new();
    for line in input
        .lines()
        .map(str::trim_start)
        .filter(|s| s.starts_with("declare "))
    {
        let line = strip_comment(line);
        let Some((_, name)) = line.split_once('@') else {
            continue;
        };
        let Some((name, _)) = name.split_once('(') else {
            continue;
        };
        let name = name.trim_end();
        if (hooks.contains(name)
            || matches!(
                name,
                "memcpy"
                    | "memset"
                    | "memmove"
                    | "strlen"
                    | "strnlen"
                    | "memcmp"
                    | "bcmp"
                    | "strcmp"
                    | "strncmp"
                    | "memchr"
                    | "strchr"
                    | "strrchr"
                    | "bsearch"
                    | "qsort"
            ))
            && needed.insert(name, line).is_some()
        {
            return Err("duplicate C library declaration".into());
        }
    }
    if needed.is_empty() {
        return Ok(());
    }
    for source in [
        include_str!("libc.ll"),
        include_str!("libc-order.ll"),
        HOOKS,
    ]
    .into_iter()
    .flat_map(|s| s.split_terminator("\n}"))
    {
        let mut lines = source.trim_start().lines();
        let Some(first) = lines.next().filter(|s| s.starts_with("define ")) else {
            continue;
        };
        let sig = header(first)?;
        let Some(&decl) = needed.get(sig.name) else {
            continue;
        };
        if bodies.iter().any(|b| b.sig.name == sig.name)
            || !libc_signature(decl, &sig).unwrap_or(false)
        {
            continue;
        }
        if bodies.len() >= 1024 {
            return Err("too many functions after library linking".into());
        }
        let code = lines
            .enumerate()
            .map(|(i, s)| (i + 1, s.trim()))
            .collect::<Vec<_>>();
        bodies.push(collect(sig, &code)?);
    }
    Ok(())
}

fn libc_signature(decl: &str, sig: &Signature<'_>) -> Parsed<bool> {
    let mut c = Cursor(decl);
    c.expect("declare")?;
    c.take("dso_local");
    c.take("ccc");
    c.attributes()?;
    if c.ret_ty()? != sig.ret || c.name('@')? != sig.name {
        return Ok(false);
    }
    c.expect("(")?;
    for (i, (_, ty)) in sig.args.iter().enumerate() {
        if i > 0 {
            c.expect(",")?
        }
        if c.ty()? != *ty {
            return Ok(false);
        }
        c.attributes()?;
        if c.0.trim_start().starts_with('%') {
            c.name('%')?;
        }
    }
    Ok(c.take(")"))
}
