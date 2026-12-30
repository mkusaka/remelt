//! Fixed numeric vector operands lower directly into scalar instructions.
//! No generated names or reparsing of synthetic LLVM source.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Shape {
    n: usize,
    w: u32,
    float: bool,
    pointer: bool,
}

impl Shape {
    fn new(n: usize, ty: Ty) -> Parsed<Self> {
        match ty {
            Ty::Int(w) => Ok(Self {
                n,
                w,
                float: false,
                pointer: false,
            }),
            Ty::Float(w @ (32 | 64)) => Ok(Self {
                n,
                w,
                float: true,
                pointer: false,
            }),
            _ => Err("expected numeric lane".into()),
        }
    }
    fn ty(self) -> Ty {
        if self.pointer {
            Ty::Ptr
        } else if self.float {
            Ty::Float(self.w)
        } else {
            Ty::Int(self.w)
        }
    }
    fn literal(self, s: &str) -> Parsed<u64> {
        if !self.float {
            return int_literal(s, self.w);
        }
        match float_constant(s, self.w)? {
            Val::Imm(x) => Ok(x),
            _ => Err("expected constant floating lane".into()),
        }
    }
}

// Insertion and permutation keep missing lanes. PHIs lower them to scalar poison.
#[derive(Clone)]
pub(super) struct Vector {
    shape: Shape,
    lanes: Vec<Option<Val>>,
}

// A vector PHI may refer to a vector defined later on its backedge.
pub(super) struct PhiLane(Shape, usize);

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
        self.operand_shape(false)
    }

    // Only explicitly supported operations may consume pointer lanes.
    fn operand_shape(&mut self, allow_pointer: bool) -> Parsed<Shape> {
        let mut c = self.angles()?;
        let n = c
            .next()?
            .parse::<usize>()
            .map_err(|_| "invalid vector length")?;
        c.expect("x")?;
        let ty = c.ty()?;
        let shape = if allow_pointer && ty == Ty::Ptr {
            Shape {
                n,
                w: ty.bits(),
                float: false,
                pointer: true,
            }
        } else {
            Shape::new(n, ty)?
        };
        c.end()?;
        if !(1..=16).contains(&n) || !matches!(shape.w, 1 | 8 | 16 | 32 | 64) {
            return Err("unsupported vector shape".into());
        }
        Ok(shape)
    }

    // With default LLVM vector alignment a power-of-two byte extent
    // has no tail padding. A packed mask has no byte-addressable lanes.
    pub(super) fn vector_storage(
        &mut self,
        layout: StructLayout,
    ) -> Parsed<(usize, Option<usize>)> {
        let Shape { n, w, .. } = self.shape()?;
        let bits = n * w as usize;
        if !layout.default_vectors || bits < 8 || !bits.is_power_of_two() {
            return Err("unsupported vector storage layout".into());
        }
        Ok((bits / 8, (w != 1).then_some(w as usize / 8)))
    }

    fn constants(&mut self, shape: Shape) -> Parsed<Vec<Option<u64>>> {
        if self.take("zeroinitializer") {
            return Ok(vec![Some(0); shape.n]);
        }
        if self.take("splat") {
            self.expect("(")?;
            if self.ty()? != shape.ty() {
                return Err("vector splat type mismatch".into());
            }
            let x = shape.literal(self.next()?)?;
            self.expect(")")?;
            return Ok(vec![Some(x); shape.n]);
        }
        let mut c = self.angles()?;
        let mut lanes = Vec::with_capacity(shape.n);
        for i in 0..shape.n {
            if i > 0 {
                c.expect(",")?;
            }
            if c.ty()? != shape.ty() {
                return Err("vector lane type mismatch".into());
            }
            lanes.push(if c.take("poison") {
                None
            } else {
                Some(shape.literal(c.next()?)?)
            });
        }
        c.end()?;
        Ok(lanes)
    }
}

fn concrete(lane: Option<Val>) -> Parsed<Val> {
    lane.ok_or_else(|| "observed poison vector lane".into())
}

impl Decoder<'_, '_> {
    fn lane_index(&mut self, c: &mut Cursor<'_>, n: usize) -> Parsed<Val> {
        c.expect(",")?;
        let (ty, idx) = self.typed(c)?;
        ty.integer()?;
        if matches!(idx,Val::Imm(v) if v>=n as u64) {
            return Err("vector index outside lanes".into());
        }
        Ok(idx)
    }

    // Index operands are already truncated to their declared integer
    // widths. Compare as unsigned words so even i1 cannot alias lane 2.
    fn lane_test(&mut self, pred: &str, index: Val, lane: usize) -> Parsed<Val> {
        let tmp = self.temp_reg()?;
        self.lowered_prefix.push(Inst::Cmp(
            tmp,
            pred.into(),
            64,
            index,
            Val::Imm(lane as u64),
        ));
        Ok(Val::Reg(tmp))
    }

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
        if shape.pointer {
            if c.take("zeroinitializer") {
                return Ok(vec![Some(Val::Imm(0)); shape.n]);
            }
            return Err("expected pointer vector or null initializer".into());
        }
        Ok(c.constants(shape)?
            .into_iter()
            .map(|v| v.map(Val::Imm))
            .collect())
    }

    // A temporary PHI edge carries the ID of the incoming vector marker.
    // Resolve all such references after decoding, before returning any IR.
    pub(super) fn resolve_vector_phis(&self, blocks: &mut [Vec<Inst>]) -> Parsed<()> {
        for block in blocks {
            for inst in block {
                let Inst::Phi(dst, inputs) = inst else { break };
                let Some(&PhiLane(shape, lane)) = self.vector_phis.get(dst) else {
                    continue;
                };
                for (_, input) in inputs {
                    if let Val::Reg(reg) = input {
                        let source = self.vectors.get(reg).ok_or("expected vector phi input")?;
                        if source.shape != shape {
                            return Err("vector phi shape mismatch".into());
                        }
                        *input = source.lanes[lane].unwrap_or(Val::Poison);
                    }
                }
            }
        }
        Ok(())
    }

    fn phi_lanes(&mut self, c: &mut Cursor<'_>, shape: Shape) -> Parsed<Vec<Option<Val>>> {
        let mut edges = vec![Vec::new(); shape.n];
        loop {
            c.expect("[")?;
            *self.expansion_budget = self
                .expansion_budget
                .checked_sub(shape.n - 1)
                .ok_or("vector phi edge budget exceeded")?;
            let reg = c.0.trim_start().starts_with('%');
            let values = if reg {
                vec![Some(self.value(c, Ty::Void)?); shape.n]
            } else {
                self.vector_operand(c, shape)?
            };
            c.expect(",")?;
            let pred = self.label(c)?;
            if reg {
                let u = self.uses.last_mut().ok_or("missing vector phi use")?;
                u.block = pred;
                u.pos = usize::MAX;
            }
            for (incoming, x) in edges.iter_mut().zip(values) {
                incoming.push((pred, x.unwrap_or(Val::Poison)));
            }
            c.expect("]")?;
            if !c.take(",") {
                break;
            }
        }
        let mut lanes = Vec::with_capacity(shape.n);
        for (i, incoming) in edges.into_iter().enumerate() {
            let lane = self.temp_reg()?;
            self.vector_phis.insert(lane, PhiLane(shape, i));
            self.lowered_prefix.push(Inst::Phi(lane, incoming));
            lanes.push(Some(Val::Reg(lane)));
        }
        Ok(lanes)
    }

    pub(super) fn vector_reduce(
        &mut self,
        kind: &str,
        mut c: Cursor<'_>,
        dst: Option<usize>,
        ret: Ty,
    ) -> Parsed<Inst> {
        let (op, suffix) = kind
            .split_once(".v")
            .ok_or("expected vector reduction type")?;
        if !matches!(
            op,
            "add"
                | "mul"
                | "and"
                | "or"
                | "xor"
                | "smin"
                | "smax"
                | "umin"
                | "umax"
                | "fadd"
                | "fmul"
        ) {
            return Err("unsupported vector reduction".into());
        }
        c.expect("(")?;
        let start = if matches!(op, "fadd" | "fmul") {
            if c.ty()? != ret {
                return Err("floating reduction start type mismatch".into());
            }
            c.attributes()?;
            let initial = self.value(&mut c, ret)?;
            c.expect(",")?;
            Some(initial)
        } else {
            None
        };
        let shape @ Shape { n, w, .. } = c.shape()?;
        let lane_type = if shape.float { 'f' } else { 'i' };
        if shape.float != start.is_some()
            || ret != shape.ty()
            || suffix != format!("{n}{lane_type}{w}")
        {
            return Err("vector reduction type mismatch".into());
        }
        let lanes = self.vector_operand(&mut c, shape)?;
        c.expect(")")?;
        if c.0.trim_start().starts_with('#') {
            c.next()?;
        }
        c.end()?;
        let out = self.define(dst, ret)?;
        // Ordered FP reductions include the explicit initial value even
        // for a single lane. Preserve lane order and every rounding step.
        let (mut value, skip) = match start {
            Some(a) => (a, 0),
            None => (concrete(lanes[0])?, 1),
        };
        if n == 1 && skip == 1 {
            return Ok(Inst::Bin(out, "or".into(), w, value, Val::Imm(0)));
        }
        for (i, lane) in lanes.into_iter().enumerate().skip(skip) {
            let d = if i + 1 == n { out } else { self.temp_reg()? };
            self.lowered_prefix
                .push(Inst::Bin(d, op.into(), w, value, concrete(lane)?));
            value = Val::Reg(d);
        }
        self.lowered_prefix
            .pop()
            .ok_or_else(|| "invalid vector reduction".into())
    }

    // Fixed integer lane widths are powers of two. Every target lane
    // therefore splits exactly one source or joins complete adjacent lanes.
    // Keep even 1024-bit vectors in ordinary guest words throughout.
    fn repack(&mut self, input: Vec<Option<Val>>, from: u32, to: u32) -> Parsed<Vec<Option<Val>>> {
        let mut output = Vec::new();
        if from == to {
            for v in input {
                output.push(Some(concrete(v)?));
            }
        } else if from > to {
            for value in input {
                let x = concrete(value)?;
                for part in 0..from / to {
                    let shifted = if part == 0 {
                        x
                    } else {
                        let tmp = self.temp_reg()?;
                        self.lowered_prefix.push(Inst::Bin(
                            tmp,
                            "lshr".into(),
                            from,
                            x,
                            Val::Imm((part * to).into()),
                        ));
                        Val::Reg(tmp)
                    };
                    let d = self.temp_reg()?;
                    self.lowered_prefix
                        .push(Inst::Cast(d, "trunc".into(), from, shifted, to));
                    output.push(Some(Val::Reg(d)));
                }
            }
        } else {
            for group in input.chunks((to / from) as usize) {
                let mut acc = None;
                for (i, &part) in group.iter().enumerate() {
                    let d = self.temp_reg()?;
                    self.lowered_prefix.push(Inst::Cast(
                        d,
                        "zext".into(),
                        from,
                        concrete(part)?,
                        to,
                    ));
                    acc = Some(if let Some(prev) = acc {
                        let high = self.temp_reg()?;
                        self.lowered_prefix.push(Inst::Bin(
                            high,
                            "shl".into(),
                            to,
                            Val::Reg(d),
                            Val::Imm(i as u64 * u64::from(from)),
                        ));
                        let merged = self.temp_reg()?;
                        self.lowered_prefix.push(Inst::Bin(
                            merged,
                            "or".into(),
                            to,
                            prev,
                            Val::Reg(high),
                        ));
                        Val::Reg(merged)
                    } else {
                        Val::Reg(d)
                    });
                }
                output.push(acc);
            }
        }
        Ok(output)
    }

    pub(super) fn vector_bitcast(
        &mut self,
        mut c: Cursor<'_>,
        dst: Option<usize>,
        scalar: Option<(Ty, Val)>,
    ) -> Parsed<Inst> {
        let (from, values) = if let Some((ty, x)) = scalar {
            (Shape::new(1, ty)?, vec![Some(x)])
        } else {
            let shape = c.shape()?;
            let values = self.vector_operand(&mut c, shape)?;
            c.expect("to")?;
            (shape, values)
        };
        let vector = c.0.trim_start().starts_with('<');
        let to = if vector {
            c.shape()?
        } else {
            Shape::new(1, c.ty()?)?
        };
        c.end()?;
        if from.n * from.w as usize != to.n * to.w as usize {
            return Err("vector bitcast size mismatch".into());
        }
        let lanes = self.repack(values, from.w, to.w)?;
        if !vector {
            return Ok(Inst::Cast(
                self.define(dst, to.ty())?,
                "bitcast".into(),
                to.w,
                concrete(lanes[0])?,
                to.w,
            ));
        }
        let id = self.define(dst, Ty::Void)?;
        self.vectors.insert(id, Vector { shape: to, lanes });
        Ok(self.lowered_prefix.pop().unwrap_or(Inst::Nop))
    }

    pub(super) fn vector_select(
        &mut self,
        mut c: Cursor<'_>,
        dst: Option<usize>,
        scalar: Option<Val>,
    ) -> Parsed<Inst> {
        let (shape, conditions) = if let Some(cond) = scalar {
            let shape = c.operand_shape(true)?;
            (shape, vec![Some(cond); shape.n])
        } else {
            let mask = c.shape()?;
            if mask.w != 1 {
                return Err("expected i1 mask".into());
            }
            let conditions = self.vector_operand(&mut c, mask)?;
            c.expect(",")?;
            let shape = c.operand_shape(true)?;
            if mask.n != shape.n {
                return Err("mask length mismatch".into());
            }
            (shape, conditions)
        };
        let yes = self.vector_operand(&mut c, shape)?;
        c.expect(",")?;
        if c.operand_shape(true)? != shape {
            return Err("vector select types differ".into());
        }
        let no = self.vector_operand(&mut c, shape)?;
        c.end()?;
        let mut lanes = Vec::with_capacity(shape.n);
        for ((cond, x), y) in conditions.into_iter().zip(yes).zip(no) {
            let Some(cond) = cond else {
                lanes.push(None);
                continue;
            };
            let r = self.temp_reg()?;
            self.lowered_prefix.push(Inst::Select(
                r,
                cond,
                x.unwrap_or(Val::Poison),
                y.unwrap_or(Val::Poison),
            ));
            lanes.push(Some(Val::Reg(r)));
        }
        let id = self.define(dst, Ty::Void)?;
        self.vectors.insert(id, Vector { shape, lanes });
        Ok(self.lowered_prefix.pop().unwrap_or(Inst::Nop))
    }

    // Invalid floating conversions poison just their own lane. Keep the
    // check on the original input and feed only a legal value to the
    // trapping scalar cast, including when the source itself is poison.
    fn float_to_integer_lane(&mut self, op: &str, w: u32, value: Val, out: u32) -> Parsed<Val> {
        let signed = op == "fptosi";
        let limit = (1u128 << (out - u32::from(signed))) as f64;
        let bits = |n: f64| {
            Val::Imm(if w == 32 {
                u64::from((n as f32).to_bits())
            } else {
                n.to_bits()
            })
        };
        let low = bits(if signed { -limit } else { 0.0 });
        let truncated = self.temp_reg()?;
        let above = self.temp_reg()?;
        let below = self.temp_reg()?;
        let valid = self.temp_reg()?;
        let masked = self.temp_reg()?;
        let safe = self.temp_reg()?;
        let payload = self.temp_reg()?;
        let result = self.temp_reg()?;
        use Val::{Imm, Poison, Reg};
        self.lowered_prefix.extend([
            Inst::Unary(truncated, "trunc".into(), w, value),
            Inst::Cmp(above, "foge".into(), w, Reg(truncated), low),
            Inst::Cmp(below, "folt".into(), w, Reg(truncated), bits(limit)),
            Inst::Bin(valid, "and".into(), 1, Reg(above), Reg(below)),
            Inst::Select(masked, Reg(valid), value, Imm(0)),
            Inst::Freeze(safe, Reg(masked)),
            Inst::Cast(payload, op.into(), w, Reg(safe), out),
            Inst::Select(result, Reg(valid), Reg(payload), Poison),
        ]);
        Ok(Reg(result))
    }

    pub(super) fn vector_compare(
        &mut self,
        pred: &str,
        mut c: Cursor<'_>,
        dst: Option<usize>,
    ) -> Parsed<Inst> {
        let shape = c.operand_shape(matches!(pred, "eq" | "ne"))?;
        if shape.float != pred.starts_with('f') {
            return Err("vector comparison type mismatch".into());
        }
        let a = self.vector_operand(&mut c, shape)?;
        c.expect(",")?;
        let b = self.vector_operand(&mut c, shape)?;
        c.end()?;
        let mut lanes = Vec::with_capacity(shape.n);
        for (x, y) in a.into_iter().zip(b) {
            let (Some(x), Some(y)) = (x, y) else {
                lanes.push(None);
                continue;
            };
            let r = self.temp_reg()?;
            self.lowered_prefix.push(Inst::Cmp(
                r,
                if shape.pointer {
                    format!("p{pred}")
                } else {
                    pred.into()
                },
                shape.w,
                x,
                y,
            ));
            lanes.push(Some(Val::Reg(r)));
        }
        let id = self.define(dst, Ty::Void)?;
        self.vectors.insert(
            id,
            Vector {
                shape: Shape {
                    n: shape.n,
                    w: 1,
                    float: false,
                    pointer: false,
                },
                lanes,
            },
        );
        Ok(self.lowered_prefix.pop().unwrap_or(Inst::Nop))
    }

    pub(super) fn vector_inst(
        &mut self,
        op: &str,
        mut c: Cursor<'_>,
        dst: Option<usize>,
    ) -> Parsed<Inst> {
        let mut shape = c.operand_shape(matches!(
            op,
            "load" | "store" | "insertelement" | "extractelement" | "shufflevector" | "phi"
        ))?;
        let Shape { n, w, .. } = shape;
        let mut lanes = Vec::with_capacity(n);
        match op {
            "phi" => lanes = self.phi_lanes(&mut c, shape)?,
            "load" | "store" if w == 1 && matches!(n, 8 | 16) => {
                if op == "store" {
                    let values = self.vector_operand(&mut c, shape)?;
                    lanes = self.repack(values, 1, n as u32)?;
                }
                c.expect(",")?;
                let p = self.pointer(&mut c)?;
                c.memory_suffix()?;
                if op == "load" {
                    let r = self.temp_reg()?;
                    self.lowered_prefix.push(Inst::Load(r, n as u32, p));
                    lanes = self.repack(vec![Some(Val::Reg(r))], n as u32, 1)?;
                } else {
                    self.lowered_prefix
                        .push(Inst::Store(n as u32, concrete(lanes[0])?, p));
                }
            }
            "load" | "store" if w == 1 => return Err("packed mask memory unsupported".into()),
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
                        let tmp = self.temp_reg()?;
                        self.lowered_prefix.push(Inst::Gep(
                            tmp,
                            base,
                            (w / 8) as usize,
                            64,
                            Val::Imm(i as u64),
                        ));
                        Val::Reg(tmp)
                    };
                    if op == "load" {
                        let tmp = self.temp_reg()?;
                        self.lowered_prefix.push(Inst::Load(tmp, w, p));
                        lanes.push(Some(Val::Reg(tmp)));
                    } else {
                        self.lowered_prefix
                            .push(Inst::Store(w, concrete(lanes[i])?, p));
                    }
                }
            }
            "sext" | "zext" | "trunc" | "uitofp" | "sitofp" | "fpext" | "fptrunc" | "fptosi"
            | "fptoui" => {
                let source = self.vector_operand(&mut c, shape)?;
                c.expect("to")?;
                let target = c.shape()?;
                let valid = match (op, shape.ty(), target.ty()) {
                    ("sext" | "zext", Ty::Int(a), Ty::Int(b)) => a < b,
                    ("trunc", Ty::Int(a), Ty::Int(b)) => a > b,
                    ("uitofp" | "sitofp", Ty::Int(_), Ty::Float(_))
                    | ("fptosi" | "fptoui", Ty::Float(_), Ty::Int(_))
                    | ("fpext", Ty::Float(32), Ty::Float(64))
                    | ("fptrunc", Ty::Float(64), Ty::Float(32)) => true,
                    _ => false,
                };
                if target.n != n || !valid {
                    return Err("invalid vector cast shape".into());
                }
                for lane in source {
                    if matches!(op, "fptosi" | "fptoui") {
                        lanes.push(Some(self.float_to_integer_lane(
                            op,
                            w,
                            concrete(lane)?,
                            target.w,
                        )?));
                        continue;
                    }
                    let tmp = self.temp_reg()?;
                    self.lowered_prefix.push(Inst::Cast(
                        tmp,
                        op.into(),
                        w,
                        concrete(lane)?,
                        target.w,
                    ));
                    lanes.push(Some(Val::Reg(tmp)));
                }
                shape = target;
            }
            "insertelement" => {
                lanes = self.vector_operand(&mut c, shape)?;
                c.expect(",")?;
                let (ty, x) = self.typed(&mut c)?;
                if ty != shape.ty() {
                    return Err("inserted lane type mismatch".into());
                }
                let index = self.lane_index(&mut c, n)?;
                if let Val::Imm(i) = index {
                    lanes[i as usize] = Some(x);
                } else {
                    let valid = self.lane_test("ult", index, n)?;
                    for (i, lane) in lanes.iter_mut().enumerate() {
                        let selected = self.lane_test("eq", index, i)?;
                        let updated = self.temp_reg()?;
                        self.lowered_prefix.push(Inst::Select(
                            updated,
                            selected,
                            x,
                            lane.unwrap_or(Val::Poison),
                        ));
                        let checked = self.temp_reg()?;
                        self.lowered_prefix.push(Inst::Select(
                            checked,
                            valid,
                            Val::Reg(updated),
                            Val::Poison,
                        ));
                        *lane = Some(Val::Reg(checked));
                    }
                }
            }
            "extractelement" => {
                let values = self.vector_operand(&mut c, shape)?;
                let index = self.lane_index(&mut c, n)?;
                c.end()?;
                let Val::Imm(i) = index else {
                    let out = self.define(dst, shape.ty())?;
                    let mut value = Val::Poison;
                    for (i, lane) in values.into_iter().enumerate() {
                        let selected = self.lane_test("eq", index, i)?;
                        let reg = if i + 1 == n { out } else { self.temp_reg()? };
                        self.lowered_prefix.push(Inst::Select(
                            reg,
                            selected,
                            lane.unwrap_or(Val::Poison),
                            value,
                        ));
                        value = Val::Reg(reg);
                    }
                    return self
                        .lowered_prefix
                        .pop()
                        .ok_or_else(|| "empty vector".into());
                };
                let x = concrete(values[i as usize])?;
                return Ok(Inst::Cast(
                    self.define(dst, shape.ty())?,
                    "bitcast".into(),
                    w,
                    x,
                    w,
                ));
            }
            "shufflevector" => {
                let mut sources = self.vector_operand(&mut c, shape)?;
                c.expect(",")?;
                if c.operand_shape(true)? != shape {
                    return Err("shuffle operand shape mismatch".into());
                }
                sources.extend(self.vector_operand(&mut c, shape)?);
                c.expect(",")?;
                let mask = c.shape()?;
                if mask.float || mask.w != 32 {
                    return Err("expected i32 shuffle mask".into());
                }
                for idx in c.constants(mask)? {
                    lanes.push(match idx {
                        Some(index) => {
                            *sources.get(index as usize).ok_or("invalid shuffle index")?
                        }
                        None => None,
                    });
                }
                shape.n = mask.n;
            }
            "call"
                if matches!(
                    c.peek(),
                    Some("@llvm.x86.sse2.pslli.q" | "@llvm.x86.sse2.psrli.q")
                ) =>
            {
                let name = c.name('@')?;
                c.expect("(")?;
                if !self.sysv
                    || self.signatures.contains_key(name)
                    || shape != Shape::new(2, Ty::Int(64))?
                    || c.shape()? != shape
                {
                    return Err("invalid SSE2 shift signature".into());
                }
                c.attributes()?;
                let values = self.vector_operand(&mut c, shape)?;
                c.expect(",")?;
                c.expect("i32")?;
                c.attributes()?;
                let count = self.value(&mut c, Ty::Int(32))?;
                c.expect(")")?;
                if c.0.trim_start().starts_with('#') {
                    c.name('#')?
                        .parse::<u32>()
                        .map_err(|_| "invalid attribute group")?;
                }
                // SSE2 produces zero for every count >= 64. Mask the internal
                // shift count so even the discarded intermediate stays defined.
                let valid = self.temp_reg()?;
                let amount = self.temp_reg()?;
                self.lowered_prefix.extend([
                    Inst::Cmp(valid, "ult".into(), 32, count, Val::Imm(64)),
                    Inst::Bin(amount, "and".into(), 32, count, Val::Imm(63)),
                ]);
                let shift = if name == "llvm.x86.sse2.pslli.q" {
                    "shl"
                } else {
                    "lshr"
                };
                for value in values {
                    let shifted = self.temp_reg()?;
                    let lane = self.temp_reg()?;
                    self.lowered_prefix.extend([
                        Inst::Bin(
                            shifted,
                            shift.into(),
                            64,
                            concrete(value)?,
                            Val::Reg(amount),
                        ),
                        Inst::Select(lane, Val::Reg(valid), Val::Reg(shifted), Val::Imm(0)),
                    ]);
                    lanes.push(Some(Val::Reg(lane)));
                }
            }
            "call" if shape.float => {
                let name = c.name('@')?;
                let (kind, suffix) = name
                    .strip_prefix("llvm.")
                    .and_then(|x| x.split_once(".v"))
                    .ok_or("expected floating vector intrinsic")?;
                if self.signatures.contains_key(name) || suffix != format!("{n}f{w}") {
                    return Err("invalid floating vector intrinsic signature".into());
                }
                let arity = match kind {
                    "fma" | "fmuladd" => 3,
                    "copysign" => 2,
                    "fabs" | "sqrt" | "floor" | "ceil" | "round" | "roundeven" | "trunc" => 1,
                    _ => return Err("unsupported floating vector intrinsic".into()),
                };
                c.expect("(")?;
                let mut inputs = Vec::with_capacity(arity);
                for i in 0..arity {
                    if i > 0 {
                        c.expect(",")?;
                    }
                    if c.shape()? != shape {
                        return Err("floating vector argument type mismatch".into());
                    }
                    inputs.push(self.vector_operand(&mut c, shape)?);
                }
                c.expect(")")?;
                if c.0.trim_start().starts_with('#') {
                    c.next()?;
                }
                for i in 0..n {
                    // Elementwise intrinsics only propagate poison within a lane.
                    if inputs.iter().any(|arg| arg[i].is_none()) {
                        lanes.push(None);
                        continue;
                    }
                    let d = self.temp_reg()?;
                    let x = concrete(inputs[0][i])?;
                    let inst = match kind {
                        "fma" | "fmuladd" => {
                            Inst::Fma(d, w, x, concrete(inputs[1][i])?, concrete(inputs[2][i])?)
                        }
                        "fabs" => self.float_sign(d, w, x, None)?,
                        "copysign" => self.float_sign(d, w, x, Some(concrete(inputs[1][i])?))?,
                        _ => Inst::Unary(d, kind.into(), w, x),
                    };
                    self.lowered_prefix.push(inst);
                    lanes.push(Some(Val::Reg(d)));
                }
            }
            "fneg" if shape.float => {
                for x in self.vector_operand(&mut c, shape)? {
                    let Some(x) = x else {
                        lanes.push(None);
                        continue;
                    };
                    let tmp = self.temp_reg()?;
                    self.lowered_prefix.push(Inst::Unary(tmp, op.into(), w, x));
                    lanes.push(Some(Val::Reg(tmp)));
                }
            }
            "fadd" | "fsub" | "fmul" | "fdiv" | "frem" | "add" | "sub" | "mul" | "and" | "or"
            | "xor" | "shl" | "ashr" | "lshr" | "udiv" | "sdiv" | "urem" | "srem" | "call" => {
                if shape.float != op.starts_with('f') {
                    return Err("vector arithmetic type mismatch".into());
                }
                let mut kind = op;
                let mut input = shape;
                if op == "call" {
                    let name = c.name('@')?;
                    let (base, suffix) =
                        name.split_once(".v").ok_or("expected vector intrinsic")?;
                    kind = base
                        .strip_prefix("llvm.")
                        .ok_or("expected LLVM intrinsic")?;
                    c.expect("(")?;
                    input = c.shape()?;
                    if self.signatures.contains_key(name) {
                        return Err("vector intrinsic name collision".into());
                    }
                    if matches!(kind, "scmp" | "ucmp") {
                        if w < 2
                            || input.float
                            || input.n != n
                            || suffix != format!("{n}i{w}.v{n}i{}", input.w)
                        {
                            return Err("invalid vector comparison signature".into());
                        }
                    } else if !matches!(
                        kind,
                        "abs"
                            | "ctlz"
                            | "cttz"
                            | "ctpop"
                            | "bswap"
                            | "bitreverse"
                            | "fshl"
                            | "fshr"
                            | "sadd.sat"
                            | "ssub.sat"
                            | "smulh"
                            | "umulh"
                            | "sshl.sat"
                            | "ushl.sat"
                            | "usub.sat"
                            | "uadd.sat"
                            | "smin"
                            | "smax"
                            | "umin"
                            | "umax"
                    ) || suffix != format!("{n}i{w}")
                        || input != shape
                    {
                        return Err("unsupported vector intrinsic".into());
                    }
                }
                let left = self.vector_operand(&mut c, input)?;
                if matches!(
                    kind,
                    "abs" | "ctlz" | "cttz" | "ctpop" | "bswap" | "bitreverse"
                ) {
                    if kind == "bswap" && !matches!(w, 16 | 32 | 64) {
                        return Err("invalid vector byte swap width".into());
                    }
                    let exceptional = if matches!(kind, "abs" | "ctlz" | "cttz") {
                        c.expect(",")?;
                        c.expect("i1")?;
                        c.attributes()?;
                        match self.value(&mut c, Ty::Int(1))? {
                            Val::Imm(0) => None,
                            Val::Imm(1) => Some(if kind == "abs" { 1u64 << (w - 1) } else { 0 }),
                            _ => return Err("expected constant poison flag".into()),
                        }
                    } else {
                        None
                    };
                    c.expect(")")?;
                    if c.0.trim_start().starts_with('#') {
                        c.next()?;
                    }
                    for lane in left {
                        let Some(x) = lane else {
                            lanes.push(None);
                            continue;
                        };
                        let r = self.temp_reg()?;
                        self.lowered_prefix.push(Inst::Unary(r, kind.into(), w, x));
                        let mut result = Val::Reg(r);
                        if let Some(limit) = exceptional {
                            let cmp = self.temp_reg()?;
                            let masked = self.temp_reg()?;
                            self.lowered_prefix.push(Inst::Cmp(
                                cmp,
                                "eq".into(),
                                w,
                                x,
                                Val::Imm(limit),
                            ));
                            self.lowered_prefix.push(Inst::Select(
                                masked,
                                Val::Reg(cmp),
                                Val::Poison,
                                result,
                            ));
                            result = Val::Reg(masked);
                        }
                        lanes.push(Some(result));
                    }
                } else {
                    c.expect(",")?;
                    if op == "call" && c.shape()? != input {
                        return Err("vector argument type mismatch".into());
                    }
                    let right = self.vector_operand(&mut c, input)?;
                    let counts = if matches!(kind, "fshl" | "fshr") {
                        c.expect(",")?;
                        if c.shape()? != shape {
                            return Err("vector count type mismatch".into());
                        }
                        Some(self.vector_operand(&mut c, shape)?)
                    } else {
                        None
                    };
                    if op == "call" {
                        c.expect(")")?;
                        if c.0.trim_start().starts_with('#') {
                            c.next()?;
                        }
                    }
                    for (i, (x, y)) in left.into_iter().zip(right).enumerate() {
                        let (Some(x), Some(y)) = (x, y) else {
                            // Keep the existing checks for eager integer traps and
                            // for intrinsics with separate operand constraints.
                            if matches!(op, "udiv" | "sdiv" | "urem" | "srem" | "call") {
                                return Err("observed poison vector lane".into());
                            }
                            lanes.push(None);
                            continue;
                        };
                        let tmp = self.temp_reg()?;
                        let inst = match &counts {
                            Some(shifts) => {
                                self.funnel(tmp, w, kind == "fshl", [x, y, concrete(shifts[i])?])?
                            }
                            None if matches!(kind, "scmp" | "ucmp") => {
                                self.compare_lane(tmp, w, input.w, kind == "scmp", [x, y])?
                            }
                            None if matches!(kind, "sshl.sat" | "ushl.sat") => {
                                self.sat_shift(tmp, w, kind == "sshl.sat", x, y)?
                            }
                            None if matches!(kind, "sadd.sat" | "ssub.sat") => {
                                self.signed_sat(tmp, w, kind == "sadd.sat", x, y)?
                            }
                            None => Inst::Bin(tmp, kind.into(), w, x, y),
                        };
                        self.lowered_prefix.push(inst);
                        lanes.push(Some(Val::Reg(tmp)));
                    }
                }
            }
            _ => return Err("unsupported vector operation".into()),
        }
        c.end()?;
        if op != "store" {
            let id = self.define(dst, Ty::Void)?;
            self.vectors.insert(id, Vector { shape, lanes });
        }
        Ok(self.lowered_prefix.pop().unwrap_or(Inst::Nop))
    }
}

include!("wide.rs");
