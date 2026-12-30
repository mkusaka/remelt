//! Private memory only. No host atomic instruction or shared memory is involved.
use super::*;

fn width(ty: Ty) -> Parsed<u32> {
    match ty {
        Ty::Int(w @ (8 | 16 | 32 | 64)) | Ty::Float(w @ (32 | 64)) => Ok(w),
        Ty::Ptr => Ok(64),
        _ => Err("unsupported atomic width or type".into()),
    }
}

fn ordering(c: &mut Cursor<'_>, op: &str) -> Parsed<()> {
    let order = c.next()?;
    let valid = match op {
        "load" => matches!(order, "unordered" | "monotonic" | "acquire" | "seq_cst"),
        "store" => matches!(order, "unordered" | "monotonic" | "release" | "seq_cst"),
        "fence" => matches!(order, "acquire" | "release" | "acq_rel" | "seq_cst"),
        _ => matches!(
            order,
            "monotonic" | "acquire" | "release" | "acq_rel" | "seq_cst"
        ),
    };
    if !valid {
        return Err("invalid atomic ordering or unsupported scope".into());
    }
    if op == "cmpxchg" {
        let failure = c.next()?;
        let allowed = match failure {
            "monotonic" => true,
            "acquire" => matches!(order, "acquire" | "acq_rel" | "seq_cst"),
            "seq_cst" => order == "seq_cst",
            _ => false,
        };
        if !allowed {
            return Err("unsupported compare-exchange failure ordering".into());
        }
    }
    Ok(())
}

fn suffix(mut c: Cursor<'_>, op: &str, w: u32) -> Parsed<()> {
    ordering(&mut c, op)?;
    if matches!(op, "load" | "store") || c.peek() == Some(",") {
        c.expect(",")?;
        c.expect("align")?;
        let n = c
            .next()?
            .parse::<u64>()
            .map_err(|_| "invalid atomic alignment")?;
        if !n.is_power_of_two() || n > 1 << 32 || n < u64::from(w / 8) {
            return Err("invalid atomic alignment".into());
        }
    }
    c.end()
}

impl Decoder<'_, '_> {
    pub(super) fn atomic_inst(
        &mut self,
        op: &str,
        mut c: Cursor<'_>,
        dst: Option<usize>,
    ) -> Parsed<Inst> {
        match op {
            "fence" => {
                ordering(&mut c, op)?;
                c.end()?;
                Ok(Inst::Nop)
            }
            "load" => {
                let ty = c.ty()?;
                let w = width(ty)?;
                c.expect(",")?;
                let p = self.pointer(&mut c)?;
                suffix(c, op, w)?;
                Ok(Inst::Load(self.define(dst, ty)?, w, p))
            }
            "store" => {
                let (ty, v) = self.typed(&mut c)?;
                let w = width(ty)?;
                c.expect(",")?;
                let p = self.pointer(&mut c)?;
                suffix(c, op, w)?;
                Ok(Inst::Store(w, v, p))
            }
            "cmpxchg" => {
                // A weak operation may fail spuriously. Pick the permitted
                // no-spurious-failure execution in our private memory model.
                c.take("weak");
                let p = self.pointer(&mut c)?;
                c.expect(",")?;
                let (ty, expected) = self.typed(&mut c)?;
                if matches!(ty, Ty::Float(_)) {
                    return Err("floating compare-exchange requires integer bitcasts".into());
                }
                let w = width(ty)?;
                c.expect(",")?;
                let (rhs, desired) = self.typed(&mut c)?;
                if ty != rhs {
                    return Err("compare-exchange types differ".into());
                }
                suffix(c, op, w)?;
                let id = self.define(dst, Ty::Void)?;
                let old = self.temp_reg()?;
                let equal = self.temp_reg()?;
                let next = self.temp_reg()?;
                self.lowered_prefix.extend([
                    Inst::Load(old, w, p),
                    Inst::Cmp(equal, "eq".into(), w, Val::Reg(old), expected),
                    Inst::Select(next, Val::Reg(equal), desired, Val::Reg(old)),
                ]);
                self.records.insert(
                    id,
                    aggregate::Record {
                        types: vec![ty, Ty::Int(1)],
                        fields: vec![Some(Val::Reg(old)), Some(Val::Reg(equal))],
                    },
                );
                // The location must be writable, even when a failed exchange
                // writes its original bytes back to this private allocation.
                Ok(Inst::Store(w, Val::Reg(next), p))
            }
            "atomicrmw" => {
                let kind = c.next()?;
                let p = self.pointer(&mut c)?;
                c.expect(",")?;
                let (ty, x) = self.typed(&mut c)?;
                let w = width(ty)?;
                suffix(c, op, w)?;
                let id = self.define(dst, ty)?;
                self.lowered_prefix.push(Inst::Load(id, w, p));
                if kind == "xchg" {
                    return Ok(Inst::Store(w, x, p));
                }
                if !matches!(ty, Ty::Int(_)) {
                    return Err("expected integer atomic update".into());
                }
                if matches!(kind, "uinc_wrap" | "udec_wrap") {
                    let increment = kind == "uinc_wrap";
                    let edge = self.temp_reg()?;
                    let stepped = self.temp_reg()?;
                    let result = self.temp_reg()?;
                    let old = Val::Reg(id);
                    let zero = Val::Imm(0);
                    let one = Val::Imm(1);
                    let (test, step, reset) = if increment {
                        ("uge", "add", zero)
                    } else {
                        ("ugt", "sub", x)
                    };
                    self.lowered_prefix
                        .push(Inst::Cmp(edge, test.into(), w, old, x));
                    self.lowered_prefix
                        .push(Inst::Bin(stepped, step.into(), w, old, one));
                    let wrap = if increment {
                        Val::Reg(edge)
                    } else {
                        let empty = self.temp_reg()?;
                        let either = self.temp_reg()?;
                        self.lowered_prefix
                            .push(Inst::Cmp(empty, "eq".into(), w, old, zero));
                        self.lowered_prefix.push(Inst::Bin(
                            either,
                            "or".into(),
                            1,
                            Val::Reg(edge),
                            Val::Reg(empty),
                        ));
                        Val::Reg(either)
                    };
                    self.lowered_prefix
                        .push(Inst::Select(result, wrap, reset, Val::Reg(stepped)));
                    return Ok(Inst::Store(w, Val::Reg(result), p));
                }
                let bin = match kind {
                    "add" | "sub" | "and" | "or" | "xor" | "umax" | "umin" => kind,
                    "max" => "smax",
                    "min" => "smin",
                    "nand" => "and",
                    _ => return Err("unsupported atomic operation".into()),
                };
                let mut r = self.temp_reg()?;
                self.lowered_prefix
                    .push(Inst::Bin(r, bin.into(), w, Val::Reg(id), x));
                if kind == "nand" {
                    let tmp = self.temp_reg()?;
                    self.lowered_prefix.push(Inst::Bin(
                        tmp,
                        "xor".into(),
                        w,
                        Val::Reg(r),
                        Val::Imm(u64::MAX >> (64 - w)),
                    ));
                    r = tmp;
                }
                Ok(Inst::Store(w, Val::Reg(r), p))
            }
            _ => Err("unsupported atomic operation".into()),
        }
    }
}
