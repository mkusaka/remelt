//! Fixed integer vector operands lower directly into scalar instructions.
//! No generated names or reparsing of synthetic LLVM source.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Shape {
    n: usize,
    w: u32,
}

// Only insertion and permutation may retain an unobserved poison lane.
#[derive(Clone)]
pub(super) struct Vector {
    shape: Shape,
    lanes: Vec<Option<Val>>,
}

impl<'a> Cursor<'a> {
    fn angles(&mut self) -> Parsed<Cursor<'a>> {
        let (text, rest) = self
            .0
            .trim_start()
            .strip_prefix('<')
            .and_then(|s| s.split_once('>'))
            .ok_or("expected fixed vector")?;
        self.0 = rest;
        Ok(Cursor(text))
    }

    fn shape(&mut self) -> Parsed<Shape> {
        let mut c = self.angles()?;
        let n = c
            .next()?
            .parse::<usize>()
            .map_err(|_| "invalid vector length")?;
        c.expect("x")?;
        let w = c.ty()?.integer()?;
        c.end()?;
        if !(1..=16).contains(&n) || !matches!(w, 8 | 16 | 32 | 64) {
            return Err("unsupported vector shape".into());
        }
        Ok(Shape { n, w })
    }

    fn constants(&mut self, shape: Shape) -> Parsed<Vec<u64>> {
        if self.take("zeroinitializer") {
            return Ok(vec![0; shape.n]);
        }
        let mut c = self.angles()?;
        let mut lanes = Vec::with_capacity(shape.n);
        for i in 0..shape.n {
            if i > 0 {
                c.expect(",")?;
            }
            if c.ty()? != Ty::Int(shape.w) {
                return Err("vector lane type mismatch".into());
            }
            lanes.push(int_literal(c.next()?, shape.w)?);
        }
        c.end()?;
        Ok(lanes)
    }

    fn lane(&mut self, n: usize) -> Parsed<usize> {
        self.expect(",")?;
        let width = self.ty()?.integer()?;
        let index = int_literal(self.next()?, width)?;
        if index >= n as u64 {
            return Err("vector index outside lanes".into());
        }
        Ok(index as usize)
    }
}

fn concrete(lane: Option<Val>) -> Parsed<Val> {
    lane.ok_or_else(|| "observed poison vector lane".into())
}

impl Decoder<'_, '_> {
    fn vector_operand(&mut self, c: &mut Cursor<'_>, shape: Shape) -> Parsed<Vec<Option<Val>>> {
        if c.take("poison") {
            return Ok(vec![None; shape.n]);
        }
        if c.0.trim_start().starts_with('%') {
            // No scalar definition can have type void. Use it as the SSA
            // marker, then check the full vector type in the side table.
            let Val::Reg(r) = self.value(c, Ty::Void)? else {
                return Err("expected vector register".into());
            };
            let v = self
                .vectors
                .get(&r)
                .ok_or("expected earlier vector definition")?;
            if v.shape != shape {
                return Err("vector operand shape mismatch".into());
            }
            return Ok(v.lanes.clone());
        }
        Ok(c.constants(shape)?
            .into_iter()
            .map(|v| Some(Val::Imm(v)))
            .collect())
    }

    fn lane_reg(&mut self) -> Parsed<usize> {
        let id = self.defs.len();
        if id >= 16384 {
            return Err("vector exceeds register budget".into());
        }
        self.defs.push(None);
        Ok(id)
    }

    pub(super) fn vector_inst(
        &mut self,
        op: &str,
        mut c: Cursor<'_>,
        dst: Option<usize>,
    ) -> Parsed<Inst> {
        let mut shape = c.shape()?;
        let Shape { n, w } = shape;
        let mut lanes = Vec::with_capacity(n);
        match op {
            "load" | "store" => {
                if op == "store" {
                    lanes = self.vector_operand(&mut c, shape)?;
                }
                c.expect(",")?;
                let base = self.pointer(&mut c)?;
                c.memory_suffix()?;
                for i in 0..n {
                    let p = if i == 0 {
                        base
                    } else {
                        let tmp = self.lane_reg()?;
                        self.vector_prefix.push(Inst::Gep(
                            tmp,
                            base,
                            (w / 8) as usize,
                            64,
                            Val::Imm(i as u64),
                        ));
                        Val::Reg(tmp)
                    };
                    if op == "load" {
                        let tmp = self.lane_reg()?;
                        self.vector_prefix.push(Inst::Load(tmp, w, p));
                        lanes.push(Some(Val::Reg(tmp)));
                    } else {
                        self.vector_prefix
                            .push(Inst::Store(w, concrete(lanes[i])?, p));
                    }
                }
            }
            "insertelement" => {
                lanes = self.vector_operand(&mut c, shape)?;
                c.expect(",")?;
                let (ty, x) = self.typed(&mut c)?;
                if ty != Ty::Int(w) {
                    return Err("inserted lane type mismatch".into());
                }
                lanes[c.lane(n)?] = Some(x);
            }
            "extractelement" => {
                let values = self.vector_operand(&mut c, shape)?;
                let x = concrete(values[c.lane(n)?])?;
                c.end()?;
                return Ok(Inst::Cast(
                    self.define(dst, Ty::Int(w))?,
                    "bitcast".into(),
                    w,
                    x,
                    w,
                ));
            }
            "shufflevector" => {
                let mut sources = self.vector_operand(&mut c, shape)?;
                c.expect(",")?;
                if c.shape()? != shape {
                    return Err("shuffle operand shape mismatch".into());
                }
                sources.extend(self.vector_operand(&mut c, shape)?);
                c.expect(",")?;
                let mask = c.shape()?;
                if mask.w != 32 {
                    return Err("expected i32 shuffle mask".into());
                }
                for idx in c.constants(mask)? {
                    lanes.push(*sources.get(idx as usize).ok_or("invalid shuffle index")?);
                }
                shape.n = mask.n;
            }
            "add" | "sub" | "mul" | "and" | "or" | "xor" | "call" => {
                let mut kind = op;
                if op == "call" {
                    let name = c.name('@')?;
                    let (base, suffix) =
                        name.split_once(".v").ok_or("expected vector intrinsic")?;
                    kind = base
                        .strip_prefix("llvm.")
                        .ok_or("expected LLVM intrinsic")?;
                    if !matches!(kind, "usub.sat" | "uadd.sat")
                        || suffix != format!("{n}i{w}")
                        || self.signatures.contains_key(name)
                    {
                        return Err("unsupported vector intrinsic".into());
                    }
                    c.expect("(")?;
                    if c.shape()? != shape {
                        return Err("vector argument type mismatch".into());
                    }
                }
                let left = self.vector_operand(&mut c, shape)?;
                c.expect(",")?;
                if op == "call" && c.shape()? != shape {
                    return Err("vector argument type mismatch".into());
                }
                let right = self.vector_operand(&mut c, shape)?;
                if op == "call" {
                    c.expect(")")?;
                }
                for (x, y) in left.into_iter().zip(right) {
                    let tmp = self.lane_reg()?;
                    self.vector_prefix.push(Inst::Bin(
                        tmp,
                        kind.into(),
                        w,
                        concrete(x)?,
                        concrete(y)?,
                    ));
                    lanes.push(Some(Val::Reg(tmp)));
                }
            }
            _ => return Err("unsupported vector operation".into()),
        }
        c.end()?;
        if op != "store" {
            let id = self.define(dst, Ty::Void)?;
            self.vectors.insert(id, Vector { shape, lanes });
        }
        Ok(self.vector_prefix.pop().unwrap_or(Inst::Nop))
    }
}
