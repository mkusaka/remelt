//! Flat first-class records. Unlike storage layout these values have no padding.
use super::*;

pub(super) struct Record {
    pub(super) types: Vec<Ty>,
    pub(super) fields: Vec<Option<Val>>,
}

impl Cursor<'_> {
    fn field_types(&mut self) -> Parsed<Vec<Ty>> {
        self.expect("{")?;
        let mut types = Vec::new();
        loop {
            if types.len() >= 16 {
                return Err("too many aggregate fields".into());
            }
            types.push(self.ty()?);
            if self.take("}") {
                return Ok(types);
            }
            self.expect(",")?;
        }
    }

    fn field_index(&mut self, count: usize) -> Parsed<usize> {
        self.expect(",")?;
        self.next()?
            .parse::<usize>()
            .ok()
            .filter(|i| *i < count)
            .ok_or_else(|| "invalid aggregate field index".into())
    }
}

impl Decoder<'_, '_> {
    pub(super) fn record_operand(
        &mut self,
        c: &mut Cursor<'_>,
        types: &[Ty],
    ) -> Parsed<Vec<Option<Val>>> {
        if c.take("poison") {
            return Ok(vec![None; types.len()]);
        }
        if c.take("zeroinitializer") {
            return Ok(vec![Some(Val::Imm(0)); types.len()]);
        }
        if c.take("{") {
            let mut fields = Vec::with_capacity(types.len());
            for (i, &ty) in types.iter().enumerate() {
                if i > 0 {
                    c.expect(",")?;
                }
                if c.ty()? != ty || c.0.trim_start().starts_with('%') {
                    return Err("expected typed aggregate constant".into());
                }
                fields.push(if c.take("poison") {
                    None
                } else {
                    Some(self.value(c, ty)?)
                });
            }
            c.expect("}")?;
            return Ok(fields);
        }
        let Val::Reg(id) = self.value(c, Ty::Void)? else {
            return Err("expected record register".into());
        };
        let record = self
            .records
            .get(&id)
            .ok_or("expected earlier aggregate definition")?;
        if record.types != types {
            return Err("aggregate operand type mismatch".into());
        }
        Ok(record.fields.clone())
    }

    fn overflow_call(&mut self, c: &mut Cursor<'_>, types: &[Ty]) -> Parsed<Vec<Option<Val>>> {
        let [Ty::Int(w), Ty::Int(1)] = *types else {
            return Err("expected overflow result pair".into());
        };
        let name = c.name('@')?;
        let kind = name
            .strip_prefix("llvm.")
            .and_then(|s| s.strip_suffix(&format!(".with.overflow.i{w}")))
            .ok_or("unknown aggregate intrinsic")?;
        let op = match kind {
            "sadd" | "uadd" => "add",
            "ssub" | "usub" => "sub",
            "smul" | "umul" => "mul",
            _ => return Err("unknown aggregate intrinsic".into()),
        };
        if self.signatures.contains_key(name) || self.globals.contains_key(name) {
            return Err("intrinsic conflicts with local definition".into());
        }
        c.expect("(")?;
        let mut args = [Val::Imm(0); 2];
        for (i, x) in args.iter_mut().enumerate() {
            if i > 0 {
                c.expect(",")?;
            }
            if c.ty()? != Ty::Int(w) {
                return Err("overflow argument type mismatch".into());
            }
            c.attributes()?;
            *x = self.value(c, Ty::Int(w))?;
        }
        c.expect(")")?;
        if c.0.trim_start().starts_with('#') {
            c.next()?
                .strip_prefix('#')
                .and_then(|s| s.parse::<u32>().ok())
                .ok_or("invalid attribute group")?;
        }
        let [a, b] = args;
        let result = self.temp_reg()?;
        let flag = self.temp_reg()?;
        self.lowered_prefix
            .push(Inst::Bin(result, op.into(), w, a, b));
        let test = match kind {
            "sadd" | "ssub" => {
                // The result must change the sign of a. For addition it must
                // also differ from b. For subtraction a and b must differ.
                let x = self.temp_reg()?;
                let y = self.temp_reg()?;
                let both = self.temp_reg()?;
                let r = Val::Reg(result);
                self.lowered_prefix.extend([
                    Inst::Bin(x, "xor".into(), w, a, r),
                    Inst::Bin(y, "xor".into(), w, b, if kind == "sadd" { r } else { a }),
                    Inst::Bin(both, "and".into(), w, Val::Reg(x), Val::Reg(y)),
                ]);
                Inst::Cmp(flag, "slt".into(), w, Val::Reg(both), Val::Imm(0))
            }
            "uadd" => Inst::Cmp(flag, "ult".into(), w, Val::Reg(result), a),
            "usub" => Inst::Cmp(flag, "ult".into(), w, a, b),
            _ => {
                // Divide the allowed magnitude by max(|b|,1). If b is zero
                // signed MIN has magnitude MAX+1 but its negative sign selects
                // the larger bound, so the check still correctly returns false.
                let (a, b, limit) = if kind == "smul" {
                    let x = self.temp_reg()?;
                    let y = self.temp_reg()?;
                    let signs = self.temp_reg()?;
                    let negative = self.temp_reg()?;
                    let allowed = self.temp_reg()?;
                    let high = 1u64 << (w - 1);
                    self.lowered_prefix.extend([
                        Inst::Unary(x, "abs".into(), w, a),
                        Inst::Unary(y, "abs".into(), w, b),
                        Inst::Bin(signs, "xor".into(), w, a, b),
                        Inst::Cmp(negative, "slt".into(), w, Val::Reg(signs), Val::Imm(0)),
                        Inst::Select(
                            allowed,
                            Val::Reg(negative),
                            Val::Imm(high),
                            Val::Imm(high - 1),
                        ),
                    ]);
                    (Val::Reg(x), Val::Reg(y), Val::Reg(allowed))
                } else {
                    (a, b, Val::Imm(u64::MAX >> (64 - w)))
                };
                let divisor = self.temp_reg()?;
                let bound = self.temp_reg()?;
                self.lowered_prefix
                    .push(Inst::Bin(divisor, "umax".into(), w, b, Val::Imm(1)));
                self.lowered_prefix.push(Inst::Bin(
                    bound,
                    "udiv".into(),
                    w,
                    limit,
                    Val::Reg(divisor),
                ));
                Inst::Cmp(flag, "ugt".into(), w, a, Val::Reg(bound))
            }
        };
        self.lowered_prefix.push(test);
        Ok(vec![Some(Val::Reg(result)), Some(Val::Reg(flag))])
    }

    // All fields select the same predecessor. The record marker must
    // dominate that edge, not the block that merges the incoming values.
    fn record_phi(&mut self, c: &mut Cursor<'_>, types: &[Ty]) -> Parsed<Vec<Option<Val>>> {
        let mut components = vec![Vec::new(); types.len()];
        loop {
            c.expect("[")?;
            *self.expansion_budget = self
                .expansion_budget
                .checked_sub(types.len() - 1)
                .ok_or("aggregate phi edge budget exceeded")?;
            let is_reg = c.0.trim_start().starts_with('%');
            let fields = self.record_operand(c, types)?;
            c.expect(",")?;
            let pred = self.label(c)?;
            if is_reg {
                let usage = self.uses.last_mut().ok_or("missing aggregate phi use")?;
                usage.block = pred;
                usage.pos = usize::MAX;
                usage.edge_to = Some(self.block);
            }
            for (edges, value) in components.iter_mut().zip(fields) {
                edges.push((pred, value.ok_or("poison aggregate phi input")?));
            }
            c.expect("]")?;
            if !c.take(",") {
                break;
            }
        }
        let mut fields = Vec::with_capacity(types.len());
        for edges in components {
            let field = self.temp_reg()?;
            self.lowered_prefix.push(Inst::Phi(field, edges));
            fields.push(Some(Val::Reg(field)));
        }
        Ok(fields)
    }

    pub(super) fn aggregate_inst(
        &mut self,
        op: &str,
        mut c: Cursor<'_>,
        dst: Option<usize>,
        fast: bool,
    ) -> Parsed<Inst> {
        let types = c.field_types()?;
        let fields = if op == "phi" {
            self.record_phi(&mut c, &types)?
        } else if op == "load" {
            c.expect(",")?;
            let base = self.pointer(&mut c)?;
            c.memory_suffix()?;
            self.load_pair(&types, base)?
        } else if matches!(op, "ret" | "store") {
            return self.write_pair(&mut c, &types, op == "ret");
        } else if op == "call" {
            if c.0.trim_start().starts_with("@llvm.") {
                if fast {
                    return Err("invalid overflow intrinsic calling convention".into());
                }
                self.overflow_call(&mut c, &types)?
            } else {
                let fields = self.call_pair(&mut c, &types, fast)?;
                if dst.is_none() {
                    c.end()?;
                    return Ok(self.lowered_prefix.pop().unwrap_or(Inst::Nop));
                }
                fields
            }
        } else {
            let mut fields = self.record_operand(&mut c, &types)?;
            if op == "extractvalue" {
                let i = c.field_index(types.len())?;
                c.end()?;
                let value = fields[i].ok_or("observed poison aggregate field")?;
                let ty = types[i];
                return Ok(Inst::Cast(
                    self.define(dst, ty)?,
                    "bitcast".into(),
                    ty.bits(),
                    value,
                    ty.bits(),
                ));
            }
            c.expect(",")?;
            let ty = c.ty()?;
            let value = if c.take("poison") {
                None
            } else {
                Some(self.value(&mut c, ty)?)
            };
            let i = c.field_index(types.len())?;
            if ty != types[i] {
                return Err("inserted field type mismatch".into());
            }
            fields[i] = value;
            fields
        };
        c.end()?;
        let id = self.define(dst, Ty::Void)?;
        self.records.insert(id, Record { types, fields });
        Ok(self.lowered_prefix.pop().unwrap_or(Inst::Nop))
    }
}
