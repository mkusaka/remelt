// Never pass guest assembly to the host. Recognize only complete templates
// whose observable result is a branch with no output operands or memory effects.
impl Decoder<'_, '_> {
    fn call_branch(&mut self, lines: &[Source<'_>]) -> Parsed<Switch> {
        if !self.sysv {
            return Err("callbr requires x86-64 Linux".into());
        }
        let text = lines.iter().map(|l| l.1).collect::<Vec<_>>().join(" ");
        let mut c = Cursor(&text);
        for word in ["callbr", "void", "asm", "sideeffect"] {
            c.expect(word)?;
        }
        fn quoted<'a>(c: &mut Cursor<'a>) -> Parsed<&'a str> {
            let (value, rest) =
                c.0.trim_start()
                    .strip_prefix('"')
                    .and_then(|s| s.split_once('"'))
                    .ok_or("expected quoted asm")?;
            c.0 = rest;
            Ok(value)
        }
        let template = quoted(&mut c)?;
        c.expect(",")?;
        let constraints = quoted(&mut c)?;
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
