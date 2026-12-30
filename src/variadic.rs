//! SysV AMD64 direct calls with promoted general-purpose arguments only.
use super::*;

// Six eight-byte GP slots and eight sixteen-byte vector slots precede overflow.
// The vector slots are reserved but inaccessible to the supported argument class.
fn slot(i: usize) -> usize {
    if i < 6 { i * 8 } else { 176 + (i - 6) * 8 }
}

fn promoted(ty: Ty) -> bool {
    matches!(ty, Ty::Ptr | Ty::Int(32 | 64))
}

impl Decoder<'_, '_> {
    fn va_temp(&mut self, op: impl FnOnce(usize) -> Inst) -> Parsed<Val> {
        let reg = self.temp_reg()?;
        self.lowered_prefix.push(op(reg));
        Ok(Val::Reg(reg))
    }

    fn va_field(&mut self, base: Val, offset: usize) -> Parsed<Val> {
        self.va_temp(|r| Inst::Gep(r, base, 1, 64, Val::Imm(offset as u64)))
    }

    pub(super) fn variadic_call(
        &mut self,
        c: &mut Cursor<'_>,
        ret: Ty,
        dst: Option<usize>,
        fast: bool,
    ) -> Parsed<Inst> {
        c.expect("(")?;
        let mut fixed = Vec::new();
        while !c.take("...") {
            fixed.push(c.ty()?);
            c.expect(",")?;
        }
        c.expect(")")?;
        let name = c.name('@')?;
        if self.sysv
            && !fast
            && ret == Ty::Int(32)
            && fixed == [Ty::Ptr, Ty::Ptr]
            && self.number_declarations.contains(name)
            && !self.signatures.contains_key(name)
            && !self.globals.contains_key(name)
        {
            return self.number_call(c, name, dst);
        }
        let &(id, sig) = self
            .signatures
            .get(name)
            .ok_or("unresolved variadic call")?;
        if fast
            || !sig.variadic
            || sig.ret != ret
            || sig.args.iter().map(|a| a.1).ne(fixed.iter().copied())
        {
            return Err("variadic signature mismatch".into());
        }
        c.expect("(")?;
        let mut args = Vec::new();
        let mut anonymous = Vec::new();
        if !c.take(")") {
            loop {
                if args.len() + anonymous.len() >= 256 {
                    return Err("too many variadic arguments".into());
                }
                let ty = c.ty()?;
                c.attributes()?;
                let v = self.value(c, ty)?;
                if let Some(&expected) = fixed.get(args.len()) {
                    if ty != expected {
                        return Err("variadic fixed argument type mismatch".into());
                    }
                    args.push(v);
                } else if promoted(ty) {
                    anonymous.push((ty.bits(), v));
                } else {
                    return Err("expected promoted integer or pointer".into());
                }
                if c.take(")") {
                    break;
                }
                c.expect(",")?;
            }
        }
        if args.len() != fixed.len() {
            return Err("missing fixed argument".into());
        }
        if c.0.trim_start().starts_with('#') {
            c.next()?;
        }
        c.end()?;
        if ret != Ty::Void {
            self.define(dst, ret)?;
        } else if dst.is_some() {
            return Err("void call has result".into());
        }
        // One reusable area per invocation, even when the call site is in a loop.
        let (frame, old) = match self.va_frame {
            Some(frame) => frame,
            None => (self.temp_reg()?, 0),
        };
        self.va_frame = Some((frame, old.max(slot((args.len() + anonymous.len()).max(6)))));
        for (i, (width, v)) in anonymous.into_iter().enumerate() {
            let p = self.va_field(Val::Reg(frame), slot(args.len() + i))?;
            self.lowered_prefix.push(Inst::Store(width, v, p));
        }
        args.push(Val::Reg(frame));
        Ok(Inst::Call(dst, id, args))
    }

    pub(super) fn va_intrinsic(&mut self, c: &mut Cursor<'_>, name: &str) -> Parsed<Inst> {
        let mut ptr = |c: &mut Cursor<'_>| {
            c.expect("ptr")?;
            c.attributes()?;
            self.value(c, Ty::Ptr)
        };
        c.expect("(")?;
        let ap = ptr(c)?;
        let src = if name.starts_with("llvm.va_copy") {
            c.expect(",")?;
            Some(ptr(c)?)
        } else {
            None
        };
        c.expect(")")?;
        if c.0.trim_start().starts_with('#') {
            c.next()?;
        }
        c.end()?;
        if let Some(src) = src {
            return Ok(Inst::Copy(ap, src, Val::Imm(24), false));
        }
        if name.starts_with("llvm.va_end") {
            return Ok(Inst::Nop);
        }
        if !self.body.sig.variadic {
            return Err("va_start outside variadic body".into());
        }
        let n = self.body.sig.args.len();
        let frame = Val::Reg(n);
        let fp = self.va_field(ap, 4)?;
        let ov = self.va_field(ap, 8)?;
        let rs = self.va_field(ap, 16)?;
        let stack = self.va_field(frame, slot(n.max(6)))?;
        self.lowered_prefix.extend([
            Inst::Store(32, Val::Imm((n.min(6) * 8) as u64), ap),
            Inst::Store(32, Val::Imm(48), fp),
            Inst::Store(64, stack, ov),
        ]);
        Ok(Inst::Store(64, frame, rs))
    }

    pub(super) fn va_arg(&mut self, c: &mut Cursor<'_>, dst: Option<usize>) -> Parsed<Inst> {
        c.expect("ptr")?;
        let ap = self.value(c, Ty::Ptr)?;
        c.expect(",")?;
        let t = c.ty()?;
        if !self.sysv || !promoted(t) {
            return Err("unsupported va_arg ABI or type".into());
        }
        let gp = self.va_temp(|r| Inst::Load(r, 32, ap))?;
        let ov = self.va_field(ap, 8)?;
        let rs = self.va_field(ap, 16)?;
        let stack = self.va_temp(|r| Inst::Load(r, 64, ov))?;
        let save = self.va_temp(|r| Inst::Load(r, 64, rs))?;
        let fits = self.va_temp(|r| Inst::Cmp(r, "ult".into(), 32, gp, Val::Imm(48)))?;
        let reg = self.va_temp(|r| Inst::Gep(r, save, 1, 32, gp))?;
        let arg = self.va_temp(|r| Inst::Select(r, fits, reg, stack))?;
        let next_gp = self.va_temp(|r| Inst::Bin(r, "add".into(), 32, gp, Val::Imm(8)))?;
        let next_gp = self.va_temp(|r| Inst::Select(r, fits, next_gp, gp))?;
        let next_stack = self.va_field(stack, 8)?;
        let next_stack = self.va_temp(|r| Inst::Select(r, fits, stack, next_stack))?;
        self.lowered_prefix.extend([
            Inst::Store(32, next_gp, ap),
            Inst::Store(64, next_stack, ov),
        ]);
        Ok(Inst::Load(self.define(dst, t)?, t.bits(), arg))
    }
}

// A closed set of direct numeric conversions. No floating argument is
// admitted to the general-purpose variadic frame.
pub(super) fn number_declarations(input: &str) -> std::collections::BTreeSet<&str> {
    fn declaration(line: &str) -> Parsed<&str> {
        let mut c = Cursor(strip_comment(line));
        c.expect("declare")?;
        c.take("dso_local");
        c.take("ccc");
        c.attributes()?;
        c.expect("i32")?;
        let name = c.name('@')?;
        c.expect("(")?;
        for _ in 0..2 {
            c.expect("ptr")?;
            c.attributes()?;
            if c.0.trim_start().starts_with('%') {
                c.name('%')?;
            }
            c.expect(",")?;
        }
        c.expect("...")?;
        c.expect(")")?;
        Ok(name)
    }
    input
        .lines()
        .map(str::trim_start)
        .filter(|s| s.starts_with("declare "))
        .filter_map(|s| declaration(s).ok())
        .filter(|s| matches!(*s, "sprintf" | "sscanf" | "__isoc99_sscanf"))
        .collect()
}

impl Decoder<'_, '_> {
    fn number_call(&mut self, c: &mut Cursor<'_>, name: &str, dst: Option<usize>) -> Parsed<Inst> {
        c.expect("(")?;
        c.expect("ptr")?;
        c.attributes()?;
        let io = self.value(c, Ty::Ptr)?;
        c.expect(",")?;
        c.expect("ptr")?;
        c.attributes()?;
        let format = self
            .globals
            .get(c.name('@')?)
            .and_then(|i| self.constants.get(*i))
            .ok_or("expected immutable number format")?;
        let dst = self.define(dst, Ty::Int(32))?;
        let inst = if name == "sprintf" && format == b"null\0" {
            Inst::NumberLiteral(dst, io, "null".into())
        } else if name == "sprintf" && format == b"%i.%i.%i\0" {
            let mut parts = [0i32; 3];
            for part in &mut parts {
                c.expect(",")?;
                c.expect("i32")?;
                c.attributes()?;
                *part = int_literal(c.next()?, 32)? as i32;
            }
            let [a, b, d] = parts;
            Inst::NumberLiteral(dst, io, format!("{a}.{b}.{d}"))
        } else if name == "sprintf"
            && matches!(
                format.as_slice(),
                b"%lu\0" | b"%s/\0" | b"%s/%lu\0" | b"/%lu%s\0"
            )
        {
            let (fmt, types) = match format.as_slice() {
                b"%lu\0" => ("%lu", &[Ty::Int(64)][..]),
                b"%s/\0" => ("%s/", &[Ty::Ptr][..]),
                b"%s/%lu\0" => ("%s/%lu", &[Ty::Ptr, Ty::Int(64)][..]),
                _ => ("/%lu%s", &[Ty::Int(64), Ty::Ptr][..]),
            };
            let mut values = [Val::Imm(0); 2];
            for (&ty, value) in types.iter().zip(&mut values) {
                c.expect(",")?;
                if c.ty()? != ty {
                    return Err("path format argument type mismatch".into());
                }
                c.attributes()?;
                *value = self.value(c, ty)?;
            }
            Inst::FormatPath(dst, fmt, io, values[0], values[1])
        } else {
            let (fmt, ty) = match (name, format.as_slice()) {
                ("sprintf", b"%d\0") => ("%d", Ty::Int(32)),
                ("sprintf", b"u%04x\0") => ("u%04x", Ty::Int(32)),
                ("sprintf", b"%.4x\0") => ("%.4x", Ty::Int(32)),
                ("sprintf", b"%.4X\0") => ("%.4X", Ty::Int(32)),
                ("sprintf", b"%1.15g\0") => ("%1.15g", Ty::Float(64)),
                ("sprintf", b"%1.17g\0") => ("%1.17g", Ty::Float(64)),
                ("sscanf" | "__isoc99_sscanf", b"%lg\0") => ("%lg", Ty::Ptr),
                _ => return Err("unsupported number format".into()),
            };
            c.expect(",")?;
            if c.ty()? != ty {
                return Err("number argument type mismatch".into());
            }
            c.attributes()?;
            let arg = self.value(c, ty)?;
            Inst::NumberIo(dst, fmt, io, arg)
        };
        c.expect(")")?;
        if c.0.trim_start().starts_with('#') {
            c.next()?;
        }
        c.end()?;
        Ok(inst)
    }
}
