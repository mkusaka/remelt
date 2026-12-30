//! Integer intrinsics expressed with the ordinary checked scalar instructions.
use super::*;

impl Decoder<'_, '_> {
    fn scalar_temp(&mut self, make: impl FnOnce(usize) -> Inst) -> Parsed<Val> {
        let r = self.temp_reg()?;
        self.lowered_prefix.push(make(r));
        Ok(Val::Reg(r))
    }

    fn binary_temp(&mut self, op: &str, w: u32, a: Val, b: Val) -> Parsed<Val> {
        self.scalar_temp(|r| Inst::Bin(r, op.into(), w, a, b))
    }

    pub(super) fn funnel(
        &mut self,
        dst: usize,
        w: u32,
        left: bool,
        [a, b, k]: [Val; 3],
    ) -> Parsed<Inst> {
        let (main, other, shift, opposite) = if left {
            (a, b, "shl", "lshr")
        } else {
            (b, a, "lshr", "shl")
        };
        let width = u64::from(w);
        if w == 1 {
            return Ok(Inst::Select(dst, Val::Imm(1), main, main));
        }
        let (primary, secondary) = if let Val::Imm(count) = k {
            let n = count % width;
            if n == 0 {
                return Ok(Inst::Select(dst, Val::Imm(1), main, main));
            }
            (
                self.binary_temp(shift, w, main, Val::Imm(n))?,
                self.binary_temp(opposite, w, other, Val::Imm(width - n))?,
            )
        } else {
            let n = if w.is_power_of_two() {
                self.binary_temp("and", w, k, Val::Imm(width - 1))?
            } else {
                self.binary_temp("urem", w, k, Val::Imm(width))?
            };
            let primary = self.binary_temp(shift, w, main, n)?;
            // Split the complementary shift to avoid ever shifting by w.
            // At count zero the two shifts total w and discard every bit.
            let complement = self.binary_temp("sub", w, Val::Imm(width - 1), n)?;
            let one = self.binary_temp(opposite, w, other, Val::Imm(1))?;
            (primary, self.binary_temp(opposite, w, one, complement)?)
        };
        Ok(Inst::Bin(dst, "or".into(), w, primary, secondary))
    }

    // Reversing the shift recovers the input exactly iff no significant
    // bits were lost. Both shifts retain the ordinary count poison rules.
    pub(super) fn sat_shift(
        &mut self,
        dst: usize,
        w: u32,
        signed: bool,
        a: Val,
        k: Val,
    ) -> Parsed<Inst> {
        let shifted = self.binary_temp("shl", w, a, k)?;
        let restored = self.binary_temp(if signed { "ashr" } else { "lshr" }, w, shifted, k)?;
        let fits = self.scalar_temp(|r| Inst::Cmp(r, "eq".into(), w, a, restored))?;
        let limit = if signed {
            let negative = self.scalar_temp(|r| Inst::Cmp(r, "slt".into(), w, a, Val::Imm(0)))?;
            let min = 1u64 << (w - 1);
            self.scalar_temp(|r| Inst::Select(r, negative, Val::Imm(min), Val::Imm(min - 1)))?
        } else {
            Val::Imm(u64::MAX >> (64 - w))
        };
        Ok(Inst::Select(dst, fits, shifted, limit))
    }

    pub(super) fn signed_sat(
        &mut self,
        dst: usize,
        w: u32,
        add: bool,
        a: Val,
        b: Val,
    ) -> Parsed<Inst> {
        let result = self.binary_temp(if add { "add" } else { "sub" }, w, a, b)?;
        let flips = self.binary_temp("xor", w, a, result)?;
        // Addition overflows if both signs differ from the result. Subtraction
        // overflows if the operands differ in sign and the result changed sign.
        let other = self.binary_temp("xor", w, b, if add { result } else { a })?;
        let overflow = self.binary_temp("and", w, flips, other)?;
        let overflow =
            self.scalar_temp(|r| Inst::Cmp(r, "slt".into(), w, overflow, Val::Imm(0)))?;
        let negative = self.scalar_temp(|r| Inst::Cmp(r, "slt".into(), w, a, Val::Imm(0)))?;
        let min = 1u64 << (w - 1);
        let limit =
            self.scalar_temp(|r| Inst::Select(r, negative, Val::Imm(min), Val::Imm(min - 1)))?;
        Ok(Inst::Select(dst, overflow, limit, result))
    }

    pub(super) fn three_way(
        &mut self,
        c: &mut Cursor<'_>,
        dst: Option<usize>,
        ret: Ty,
        bits: u32,
        signed: bool,
    ) -> Parsed<Inst> {
        c.expect("(")?;
        let mut args = [Val::Imm(0); 2];
        for (idx, arg) in args.iter_mut().enumerate() {
            if idx != 0 {
                c.expect(",")?;
            }
            if c.ty()? != Ty::Int(bits) {
                return Err("comparison argument type mismatch".into());
            }
            c.attributes()?;
            *arg = self.value(c, Ty::Int(bits))?;
        }
        c.expect(")")?;
        if c.0.trim_start().starts_with('#') {
            c.next()?;
        }
        c.end()?;
        let dst = self.define(dst, ret)?;
        self.compare_lane(dst, ret.integer()?, bits, signed, args)
    }

    pub(super) fn compare_lane(
        &mut self,
        dst: usize,
        out: u32,
        bits: u32,
        signed: bool,
        [a, b]: [Val; 2],
    ) -> Parsed<Inst> {
        let predicate = if signed { "slt" } else { "ult" };
        let lt = self.scalar_temp(|r| Inst::Cmp(r, predicate.into(), bits, a, b))?;
        let ne = self.scalar_temp(|r| Inst::Cmp(r, "ne".into(), bits, a, b))?;
        let negative = Val::Imm(crate::runtime::mask(out));
        Ok(Inst::Select(dst, lt, negative, ne))
    }

    pub(super) fn integer_intrinsic(
        &mut self,
        c: &mut Cursor<'_>,
        dst: Option<usize>,
        ret: Ty,
        kind: &str,
    ) -> Parsed<Inst> {
        let w = ret.integer()?;
        c.expect("(")?;
        let mut args = [Val::Imm(0); 3];
        let count = if matches!(kind, "fshl" | "fshr") {
            3
        } else {
            2
        };
        for (i, arg) in args.iter_mut().take(count).enumerate() {
            if i > 0 {
                c.expect(",")?;
            }
            if c.ty()? != ret {
                return Err("intrinsic argument type mismatch".into());
            }
            c.attributes()?;
            *arg = self.value(c, ret)?;
        }
        if kind == "expect.with.probability" {
            c.expect(",")?;
            c.expect("double")?;
            c.attributes()?;
            let Val::Imm(bits) = float_constant(c.next()?, 64)? else {
                return Err("expected constant probability".into());
            };
            if !(0.0..=1.0).contains(&f64::from_bits(bits)) {
                return Err("invalid expectation probability".into());
            }
        }
        c.expect(")")?;
        if c.0.trim_start().starts_with('#') {
            c.next()?;
        }
        c.end()?;
        let dst = self.define(dst, ret)?;
        let [a, b, _] = args;
        match kind {
            "fshl" | "fshr" => self.funnel(dst, w, kind == "fshl", args),
            "sshl.sat" | "ushl.sat" => self.sat_shift(dst, w, kind == "sshl.sat", a, b),
            "sadd.sat" | "ssub.sat" => self.signed_sat(dst, w, kind == "sadd.sat", a, b),
            "expect" | "expect.with.probability" => Ok(Inst::Select(dst, Val::Imm(1), a, a)),
            _ => Err("unsupported integer intrinsic".into()),
        }
    }
}
