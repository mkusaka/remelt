// First-class byte types are restricted to register casts, bit fields and merges.
// Keeping them distinct avoids accepting arithmetic directly on a byte type.
impl Cursor<'_> {
    fn field_ty(&mut self) -> Parsed<Ty> {
        match self.peek() {
            Some("b8" | "b16" | "b32" | "b64") => {
                let width = self.next()?[1..]
                    .parse()
                    .map_err(|_| "invalid byte width")?;
                Ok(Ty::Byte(width))
            }
            _ => self.ty(),
        }
    }
}

impl Decoder<'_, '_> {
    fn field_temp(&mut self, make: impl FnOnce(usize) -> Inst) -> Parsed<Val> {
        let reg = self.temp_reg()?;
        self.lowered_prefix.push(make(reg));
        Ok(Val::Reg(reg))
    }

    fn byte_field(&mut self, op: &str, c: &mut Cursor<'_>, dst: Option<usize>) -> Parsed<Inst> {
        let extract = op == "bitextract";
        let first = c.field_ty()?;
        let (container, field, source, value) = if extract {
            c.expect(",")?;
            let container = c.field_ty()?;
            (container, first, self.value(c, container)?, None)
        } else {
            let base = self.value(c, first)?;
            c.expect(",")?;
            let field = c.field_ty()?;
            (first, field, base, Some(self.value(c, field)?))
        };
        let Ty::Byte(w) = container else {
            return Err("bit field requires a byte container".into());
        };
        if !matches!(field, Ty::Int(_) | Ty::Float(_) | Ty::Byte(_)) {
            return Err("unsupported bit field type".into());
        }
        c.expect(",")?;
        c.expect("i32")?;
        let offset = self.value(c, Ty::Int(32))?;
        let d = self.define(dst, first)?;
        let width = field.bits();
        if width > w {
            return Ok(Inst::Select(d, Val::Imm(1), Val::Poison, Val::Imm(0)));
        }
        // Compare before narrowing. Sanitize the shift count regardless
        // of the final selection so an invalid range has no eager effect.
        let ok = self.field_temp(|r| {
            Inst::Cmp(r, "ule".into(), 32, offset, Val::Imm(u64::from(w - width)))
        })?;
        let shift = self.field_temp(|r| Inst::Select(r, ok, offset, Val::Imm(0)))?;
        let bits = if let Some(value) = value {
            let mask = Val::Imm(u64::MAX >> (64 - width));
            let zone = self.field_temp(|r| Inst::Bin(r, "shl".into(), w, mask, shift))?;
            let keep = self.field_temp(|r| {
                Inst::Bin(r, "xor".into(), w, zone, Val::Imm(u64::MAX >> (64 - w)))
            })?;
            let outside = self.field_temp(|r| Inst::Bin(r, "and".into(), w, source, keep))?;
            let part = self.field_temp(|r| Inst::Bin(r, "shl".into(), w, value, shift))?;
            self.field_temp(|r| Inst::Bin(r, "or".into(), w, outside, part))?
        } else {
            let raw = self.field_temp(|r| Inst::Bin(r, "lshr".into(), w, source, shift))?;
            if width == w {
                raw
            } else {
                self.field_temp(|r| Inst::Cast(r, "trunc".into(), w, raw, width))?
            }
        };
        Ok(Inst::Select(d, ok, bits, Val::Poison))
    }
}
