// Clang emits private tables of signed displacements to data symbols.
// Keep them outside the ordinary symbol map: guest allocation tags are not
// linker addresses, so no raw pointer or encoded table byte may escape.
type RelativeTables<'a> = BTreeMap<&'a str, Vec<u64>>;

fn relative_targets<'a>(
    line: &'a str,
    name: &str,
    mut c: Cursor<'a>,
) -> Parsed<Option<Vec<&'a str>>> {
    if !name.ends_with(".rel") || !line.contains("ptrtoint") {
        return Ok(None);
    }
    let mut header = Cursor(line);
    header.name('@')?;
    header.expect("=")?;
    if !header.take("private")
        || !header.take("unnamed_addr")
        || !header.take("constant")
        || !c.take("[")
    {
        return Ok(None);
    }
    let n = c
        .next()?
        .parse::<usize>()
        .map_err(|_| "invalid relative table length")?;
    for token in ["x", "i32", "]", "[", "i32", "trunc"] {
        if !c.take(token) {
            return Ok(None);
        }
    }
    if !(1..=256).contains(&n) {
        return Err("relative table length outside 1..=256".into());
    }
    let mut entries = Vec::with_capacity(n);
    for i in 0..n {
        if i != 0 {
            c.expect(",")?;
            c.expect("i32")?;
            c.expect("trunc")?;
        }
        for token in ["(", "i64", "sub", "(", "i64", "ptrtoint", "(", "ptr"] {
            c.expect(token)?;
        }
        entries.push(c.name('@')?);
        for token in ["to", "i64", ")", ",", "i64", "ptrtoint", "(", "ptr"] {
            c.expect(token)?;
        }
        if c.name('@')? != name {
            return Err("relative table base mismatch".into());
        }
        for token in ["to", "i64", ")", ")", "to", "i32", ")"] {
            c.expect(token)?;
        }
    }
    c.expect("]")?;
    if c.take(",") {
        c.expect("align")?;
        c.alignment()?;
    }
    c.end()?;
    Ok(Some(entries))
}

fn relative_declaration(input: &str) -> Parsed<()> {
    let mut found = false;
    for line in input.lines().map(strip_comment).map(str::trim) {
        let Some((_, signature)) = line.split_once('@') else {
            continue;
        };
        if !line.starts_with("declare ")
            || Cursor(signature).peek() != Some("llvm.load.relative.i64")
        {
            continue;
        }
        if found {
            return Err("duplicate relative load declaration".into());
        }
        let mut c = Cursor(line);
        for token in [
            "declare",
            "ptr",
            "@llvm.load.relative.i64",
            "(",
            "ptr",
            ",",
            "i64",
            ")",
        ] {
            c.expect(token)?;
        }
        relative_suffix(c)?;
        found = true;
    }
    if !found {
        return Err("missing relative load declaration".into());
    }
    Ok(())
}

fn relative_suffix(mut c: Cursor<'_>) -> Parsed<()> {
    if c.0.trim_start().starts_with('#') {
        c.name('#')?
            .parse::<u32>()
            .map_err(|_| "invalid attribute group")?;
    }
    c.end()
}

impl Decoder<'_, '_> {
    fn relative_load(&mut self, mut c: Cursor<'_>, dst: Option<usize>) -> Parsed<Inst> {
        c.expect("(")?;
        c.expect("ptr")?;
        let targets = self
            .relative
            .get(c.name('@')?)
            .ok_or("expected private relative table")?;
        c.expect(",")?;
        c.expect("i64")?;
        let offset = self.value(&mut c, Ty::Int(64))?;
        c.expect(")")?;
        relative_suffix(c)?;

        // Match byte offsets exactly. The null sentinel can never be an
        // entry, so misalignment and out-of-range accesses always trap.
        let mut result = Val::Imm(0);
        for (i, &ptr) in targets.iter().enumerate() {
            let hit = self.temp_reg()?;
            let next = self.temp_reg()?;
            self.lowered_prefix.extend([
                Inst::Cmp(hit, "eq".into(), 64, offset, Val::Imm(4 * i as u64)),
                Inst::Select(next, Val::Reg(hit), Val::Imm(ptr), result),
            ]);
            result = Val::Reg(next);
        }
        let missing = self.temp_reg()?;
        self.lowered_prefix.extend([
            Inst::Cmp(missing, "peq".into(), 64, result, Val::Imm(0)),
            Inst::Guard(Val::Reg(missing)),
        ]);
        Ok(Inst::Cast(
            self.define(dst, Ty::Ptr)?,
            "bitcast".into(),
            64,
            result,
            64,
        ))
    }
}
