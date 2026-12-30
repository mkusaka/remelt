// Never pass guest assembly to the host. Recognize only complete templates
// with no memory effects. The empty tied operand form returns the original bits.
fn asm_string<'a>(c: &mut Cursor<'a>) -> Parsed<&'a str> {
    let (value, rest) =
        c.0.trim_start()
            .strip_prefix('"')
            .and_then(|s| s.split_once('"'))
            .ok_or("expected quoted asm")?;
    c.0 = rest;
    Ok(value)
}

impl Decoder<'_, '_> {
    fn tied_register(&mut self, mut c: Cursor<'_>, dst: Option<usize>, ret: Ty) -> Parsed<Inst> {
        if !self.sysv || !matches!(ret, Ty::Ptr | Ty::Int(64)) || !asm_string(&mut c)?.is_empty() {
            return Err("unsupported register template".into());
        }
        c.expect(",")?;
        if asm_string(&mut c)? != "=r,0,~{dirflag},~{fpsr},~{flags}" {
            return Err("unsupported register constraints".into());
        }
        c.expect("(")?;
        if c.ty()? != ret {
            return Err("tied register type mismatch".into());
        }
        c.attributes()?;
        let value = self.value(&mut c, ret)?;
        c.expect(")")?;
        if c.0.trim_start().starts_with('#') {
            c.name('#')?
                .parse::<u32>()
                .map_err(|_| "invalid attribute group")?;
        }
        c.end()?;
        Ok(Inst::Cast(
            self.define(dst, ret)?,
            "bitcast".into(),
            64,
            value,
            64,
        ))
    }

    fn call_branch(&mut self, lines: &[Source<'_>]) -> Parsed<Switch> {
        if !self.sysv {
            return Err("callbr requires x86-64 Linux".into());
        }
        let text = lines.iter().map(|l| l.1).collect::<Vec<_>>().join(" ");
        let mut c = Cursor(&text);
        for word in ["callbr", "void", "asm", "sideeffect"] {
            c.expect(word)?;
        }
        let template = asm_string(&mut c)?;
        c.expect(",")?;
        let constraints = asm_string(&mut c)?;
        let stripped = constraints
            .strip_suffix(",~{dirflag},~{fpsr},~{flags}")
            .unwrap_or(constraints);
        c.expect("(")?;
        let (selector, width, jump_when_zero) = match (template, stripped) {
            ("", "!i") => (Val::Imm(1), 1, true),
            ("jmp ${0:l}", "!i") => (Val::Imm(0), 1, true),
            ("testl $0, $0; jne ${1:l}" | "testl $0, $0; je ${1:l}", "r,!i,~{cc}") => {
                c.expect("i32")?;
                (
                    self.value(&mut c, Ty::Int(32))?,
                    32,
                    template.contains("; je "),
                )
            }
            _ => return Err("unsupported callbr assembly or constraints".into()),
        };
        c.expect(")")?;
        if c.peek().is_some_and(|a| a.starts_with('#')) {
            c.next()?[1..]
                .parse::<u32>()
                .map_err(|_| "invalid attribute group")?;
        }
        c.expect("to")?;
        c.expect("label")?;
        let fallthrough = self.label(&mut c)?;
        c.expect("[")?;
        c.expect("label")?;
        let jump = self.label(&mut c)?;
        c.expect("]")?;
        c.end()?;
        if jump == fallthrough {
            return Err("duplicate callbr successor".into());
        }
        let (zero, other) = if jump_when_zero {
            (jump, fallthrough)
        } else {
            (fallthrough, jump)
        };
        Ok(Switch {
            selector,
            width,
            cases: vec![(Val::Imm(0), zero)],
            default: Some(other),
        })
    }
}
