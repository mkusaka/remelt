// Wide intermediates never cross a call or control-flow merge.
// Each entry is a list of (low, high) words. An absent vector width is
// distinct from a single-lane vector.
#[derive(Clone)]
pub(super) struct Wide {
    lanes: Vec<[Val; 2]>,
    vector: bool,
}

fn wide_type(c: &mut Cursor<'_>, ty: &str) -> Parsed<Option<usize>> {
    if c.take(ty) {
        return Ok(None);
    }
    let mut shape = c.angles()?;
    let n = shape
        .next()?
        .parse::<usize>()
        .map_err(|_| "invalid wide vector length")?;
    if !(1..=16).contains(&n) {
        return Err("invalid wide vector length".into());
    }
    shape.expect("x")?;
    shape.expect(ty)?;
    shape.end()?;
    Ok(Some(n))
}

// Restrict dispatch to the type position. A register or label containing
// "i128" must not redirect an ordinary scalar or vector instruction.
pub(super) fn uses_wide_words(op: &str, mut c: Cursor<'_>) -> bool {
    if matches!(op, "alloca" | "load" | "store") {
        return c.peek() == Some("i128");
    }
    if !matches!(op, "zext" | "trunc" | "mul" | "xor" | "lshr") || !c.0.contains("i128") {
        return false;
    }
    if op == "zext" {
        while let Some(token) = c.scan() {
            if token == "to" {
                return wide_type(&mut c, "i128").is_ok();
            }
        }
        return false;
    }
    if matches!(op, "mul" | "trunc") {
        c.take("nuw");
    }
    wide_type(&mut c, "i128").is_ok()
}

impl Decoder<'_, '_> {
    fn wide_operand(&mut self, c: &mut Cursor<'_>, shape: Option<usize>) -> Parsed<Vec<[Val; 2]>> {
        if c.0.trim_start().starts_with('%') {
            let Val::Reg(id) = self.value(c, Ty::Void)? else {
                return Err("expected wide register".into());
            };
            let operand = self.wide.get(&id).ok_or("expected prior wide definition")?;
            if operand.vector != shape.is_some() || operand.lanes.len() != shape.unwrap_or(1) {
                return Err("wide operand type mismatch".into());
            }
            return Ok(operand.lanes.clone());
        }
        let constant = |c: &mut Cursor<'_>| -> Parsed<[Val; 2]> {
            let value = c
                .next()?
                .parse::<u64>()
                .map_err(|_| "expected unsigned word constant")?;
            Ok([Val::Imm(value), Val::Imm(0)])
        };
        let Some(n) = shape else {
            return Ok(vec![constant(c)?]);
        };
        let mut row = c.angles()?;
        let mut values = Vec::with_capacity(n);
        for j in 0..n {
            if j != 0 {
                row.expect(",")?;
            }
            row.expect("i128")?;
            values.push(constant(&mut row)?);
        }
        row.end()?;
        Ok(values)
    }

    fn wide_bin(&mut self, op: &str, a: Val, b: Val) -> Parsed<Val> {
        let d = self.temp_reg()?;
        self.lowered_prefix.push(Inst::Bin(d, op.into(), 64, a, b));
        Ok(Val::Reg(d))
    }

    fn wide_memory(&mut self, op: &str, mut c: Cursor<'_>, dst: Option<usize>) -> Parsed<Inst> {
        c.expect("i128")?;
        if op == "alloca" {
            c.memory_suffix()?;
            c.end()?;
            return Ok(Inst::Alloca(self.define(dst, Ty::Ptr)?, 16));
        }
        let stored = if op == "store" {
            if dst.is_some() {
                return Err("store cannot define a register".into());
            }
            Some(self.wide_operand(&mut c, None)?[0])
        } else {
            None
        };
        c.expect(",")?;
        let (_, base) = self.memory_pointer(&mut c)?;
        c.memory_suffix()?;
        c.end()?;
        let next = self.temp_reg()?;
        self.lowered_prefix
            .push(Inst::Gep(next, base, 1, 64, Val::Imm(8)));
        if let Some([lo, hi]) = stored {
            self.lowered_prefix.push(Inst::Store(64, lo, base));
            return Ok(Inst::Store(64, hi, Val::Reg(next)));
        }
        let (lo, hi) = (self.temp_reg()?, self.temp_reg()?);
        let id = self.define(dst, Ty::Void)?;
        self.wide.insert(
            id,
            Wide {
                lanes: vec![[Val::Reg(lo), Val::Reg(hi)]],
                vector: false,
            },
        );
        self.lowered_prefix.push(Inst::Load(lo, 64, base));
        Ok(Inst::Load(hi, 64, Val::Reg(next)))
    }

    pub(super) fn wide_inst(
        &mut self,
        op: &str,
        mut c: Cursor<'_>,
        dst: Option<usize>,
    ) -> Parsed<Inst> {
        if matches!(op, "alloca" | "load" | "store") {
            return self.wide_memory(op, c, dst);
        }
        if matches!(op, "mul" | "trunc") {
            c.take("nuw");
        }
        if op == "zext" {
            c.take("nneg");
        }
        let widening = op == "zext";
        let shape = wide_type(&mut c, if widening { "i64" } else { "i128" })?;
        let lanes = if widening {
            let input = if let Some(n) = shape {
                self.vector_operand(&mut c, Shape::new(n, Ty::Int(64))?)?
                    .into_iter()
                    .map(concrete)
                    .collect::<Parsed<Vec<_>>>()?
            } else {
                vec![self.value(&mut c, Ty::Int(64))?]
            };
            c.expect("to")?;
            if wide_type(&mut c, "i128")? != shape {
                return Err("wide extension shape mismatch".into());
            }
            input.into_iter().map(|v| [v, Val::Imm(0)]).collect()
        } else {
            let left = self.wide_operand(&mut c, shape)?;
            if op == "trunc" {
                c.expect("to")?;
                if wide_type(&mut c, "i64")? != shape {
                    return Err("wide truncation shape mismatch".into());
                }
                c.end()?;
                if let Some(n) = shape {
                    let id = self.define(dst, Ty::Void)?;
                    self.vectors.insert(
                        id,
                        Vector {
                            shape: Shape::new(n, Ty::Int(64))?,
                            lanes: left.into_iter().map(|v| Some(v[0])).collect(),
                        },
                    );
                    return Ok(Inst::Nop);
                }
                let value = left[0][0];
                return Ok(Inst::Select(
                    self.define(dst, Ty::Int(64))?,
                    Val::Imm(1),
                    value,
                    value,
                ));
            }
            c.expect(",")?;
            let right = self.wide_operand(&mut c, shape)?;
            let mut result = Vec::with_capacity(left.len());
            for ([a, b], [x, y]) in left.into_iter().zip(right) {
                result.push(match op {
                    "mul" if b == Val::Imm(0) && y == Val::Imm(0) => {
                        [self.wide_bin("mul", a, x)?, self.wide_bin("mulhi", a, x)?]
                    }
                    "xor" => [self.wide_bin("xor", a, x)?, self.wide_bin("xor", b, y)?],
                    "lshr" if x == Val::Imm(64) && y == Val::Imm(0) => [b, Val::Imm(0)],
                    _ => return Err("unsupported wide operation or operands".into()),
                });
            }
            result
        };
        c.end()?;
        let id = self.define(dst, Ty::Void)?;
        self.wide.insert(
            id,
            Wide {
                lanes,
                vector: shape.is_some(),
            },
        );
        Ok(self.lowered_prefix.pop().unwrap_or(Inst::Nop))
    }
}
