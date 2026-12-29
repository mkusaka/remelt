//! Line-oriented frontend for Clang's textual, opaque-pointer IR.
use crate::*;
use std::collections::{BTreeMap, BTreeSet};

type Parsed<T> = Result<T, String>;

#[derive(Clone, Copy)]
struct Cursor<'a>(&'a str);

impl<'a> Cursor<'a> {
    fn next(&mut self) -> Parsed<&'a str> {
        let s = self.0.trim_start();
        if s.is_empty() {
            return Err("unexpected end of line".into());
        }
        let len = match s.find(|ch: char| ch.is_whitespace() || ",()[]=:{}".contains(ch)) {
            Some(0) => 1,
            Some(n) => n,
            None => s.len(),
        };
        self.0 = &s[len..];
        Ok(&s[..len])
    }
    fn peek(self) -> Option<&'a str> {
        let mut lookahead = self;
        lookahead.next().ok()
    }
    fn take(&mut self, token: &str) -> bool {
        if self.peek() == Some(token) {
            let _ = self.next();
            true
        } else {
            false
        }
    }
    fn expect(&mut self, token: &str) -> Parsed<()> {
        if self.take(token) {
            Ok(())
        } else {
            Err(format!("expected '{token}'"))
        }
    }
    fn name(&mut self, prefix: char) -> Parsed<&'a str> {
        let s = self
            .next()?
            .strip_prefix(prefix)
            .ok_or_else(|| format!("expected {prefix} identifier"))?;
        if !valid_name(s) {
            return Err("unsupported identifier".into());
        }
        Ok(s)
    }
    fn end(self) -> Parsed<()> {
        if self.0.trim().is_empty() {
            Ok(())
        } else {
            Err("unexpected trailing tokens".into())
        }
    }
}

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-.$_".contains(&b))
}

impl Cursor<'_> {
    fn attributes(&mut self) -> Parsed<()> {
        loop {
            match self.peek() {
                Some(
                    "noundef" | "signext" | "zeroext" | "nonnull" | "noalias" | "readonly"
                    | "readnone" | "writeonly" | "nocapture" | "returned" | "inreg" | "immarg"
                    | "dead_on_unwind" | "writable" | "nofpclass_none",
                ) => {
                    self.next()?;
                }
                Some("align") => {
                    self.next()?;
                    self.alignment()?;
                }
                Some(
                    "dereferenceable"
                    | "dereferenceable_or_null"
                    | "captures"
                    | "range"
                    | "initializes",
                ) => {
                    self.next()?;
                    self.expect("(")?;
                    let mut depth = 1;
                    while depth > 0 {
                        match self.next()? {
                            "(" => depth += 1,
                            ")" => depth -= 1,
                            _ => {}
                        }
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn alignment(&mut self) -> Parsed<()> {
        if self
            .next()?
            .parse::<u64>()
            .is_ok_and(|n| n.is_power_of_two() && n <= 1 << 32)
        {
            Ok(())
        } else {
            Err("invalid alignment".into())
        }
    }

    fn memory_suffix(&mut self) -> Parsed<()> {
        if self.take(",") {
            self.expect("align")?;
            self.alignment()?;
        }
        Ok(())
    }
}

// Internally keep pointers distinct from i64, even on a 64-bit target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ty {
    Void,
    Ptr,
    Int(u32),
}

impl Ty {
    fn bits(self) -> u32 {
        match self {
            Self::Void => 0,
            Self::Ptr => 64,
            Self::Int(w) => w,
        }
    }
    fn bytes(self) -> Parsed<usize> {
        match self {
            Self::Int(1 | 8 | 16 | 32 | 64) | Self::Ptr => Ok(self.bits().div_ceil(8) as usize),
            _ => Err("unsupported memory layout".into()),
        }
    }
    fn integer(self) -> Parsed<u32> {
        match self {
            Self::Int(w) => Ok(w),
            _ => Err("expected integer".into()),
        }
    }
}

impl Cursor<'_> {
    fn ty(&mut self) -> Parsed<Ty> {
        let t = self.next()?;
        match t {
            "ptr" => Ok(Ty::Ptr),
            _ => match t.strip_prefix('i').and_then(|s| s.parse::<u32>().ok()) {
                Some(w @ 1..=64) => Ok(Ty::Int(w)),
                _ => Err("expected ptr or i1 through i64".into()),
            },
        }
    }

    fn storage(&mut self) -> Parsed<(usize, Option<usize>)> {
        if self.take("[") {
            let count = self
                .next()?
                .parse::<usize>()
                .map_err(|_| "invalid array length")?;
            self.expect("x")?;
            let elem = self.ty()?.bytes()?;
            self.expect("]")?;
            let size = count
                .checked_mul(elem)
                .filter(|n| *n <= 16 * 1024 * 1024)
                .ok_or("array too large")?;
            Ok((size, Some(elem)))
        } else {
            Ok((self.ty()?.bytes()?, None))
        }
    }

    fn ret_ty(&mut self) -> Parsed<Ty> {
        if self.take("void") {
            Ok(Ty::Void)
        } else {
            self.ty()
        }
    }
}

struct Signature<'a> {
    name: &'a str,
    args: Vec<(&'a str, Ty)>,
    ret: Ty,
}

fn header(line: &str) -> Parsed<Signature<'_>> {
    let mut c = Cursor(line);
    c.expect("define")?;
    while matches!(
        c.peek(),
        Some(
            "dso_local"
                | "dso_preemptable"
                | "private"
                | "internal"
                | "external"
                | "hidden"
                | "protected"
                | "ccc"
                | "fastcc"
                | "linkonce_odr"
                | "weak_odr"
                | "available_externally"
                | "weak"
                | "linkonce"
        )
    ) {
        c.next()?;
    }
    c.attributes()?;
    let ret = c.ret_ty()?;
    let name = c.name('@')?;
    c.expect("(")?;
    let mut args = Vec::new();
    if !c.take(")") {
        loop {
            if args.len() >= 256 {
                return Err("too many arguments".into());
            }
            let ty = c.ty()?;
            c.attributes()?;
            args.push((c.name('%')?, ty));
            if c.take(")") {
                break;
            }
            c.expect(",")?;
        }
    }
    if !c.0.trim_end().ends_with('{') || c.0.contains('}') {
        return Err("expected opening brace on definition line".into());
    }
    Ok(Signature { name, args, ret })
}

type Source<'a> = (usize, &'a str);
struct Body<'a> {
    sig: Signature<'a>,
    labels: BTreeMap<String, usize>,
    registers: BTreeMap<&'a str, usize>,
    blocks: Vec<Vec<Source<'a>>>,
}

fn collect<'a>(sig: Signature<'a>, lines: &[Source<'a>]) -> Parsed<Body<'a>> {
    let mut labels = BTreeMap::new();
    let mut registers = BTreeMap::new();
    let mut implicit = 0;
    for &(name, _) in &sig.args {
        if registers.insert(name, registers.len()).is_some() {
            return Err("duplicate argument".into());
        }
        if name.parse::<usize>().is_ok() {
            implicit += 1;
        }
    }
    let mut blocks: Vec<Vec<Source<'a>>> = Vec::new();
    for &(n, s) in lines {
        if let Some(label) = s.strip_suffix(':') {
            if !valid_name(label)
                || labels.insert(label.to_string(), blocks.len()).is_some()
                || blocks.len() >= 512
            {
                return Err(format!("line {n}: invalid, duplicate or excessive blocks"));
            }
            blocks.push(Vec::new());
            continue;
        }
        if blocks.is_empty() {
            labels.insert(implicit.to_string(), 0);
            blocks.push(Vec::new());
        }
        if s.starts_with('%') {
            let name = Cursor(s).name('%')?;
            if registers.len() >= 16384 || registers.insert(name, registers.len()).is_some() {
                return Err(format!("line {n}: duplicate or excessive registers"));
            }
        }
        if let Some(block) = blocks.last_mut() {
            block.push((n, s));
        }
    }
    if blocks.is_empty() || blocks.iter().any(Vec::is_empty) {
        return Err("missing basic block contents".into());
    }
    if registers.keys().any(|&name| labels.contains_key(name)) {
        return Err("label collides with value".into());
    }
    Ok(Body {
        sig,
        labels,
        registers,
        blocks,
    })
}

struct Use {
    reg: usize,
    ty: Ty,
    block: usize,
    pos: usize,
    line: usize,
}

struct Decoder<'a, 'b> {
    body: &'b Body<'a>,
    signatures: &'b BTreeMap<&'a str, (usize, &'b Signature<'a>)>,
    defs: Vec<Option<(Ty, usize, usize)>>,
    uses: Vec<Use>,
    block: usize,
    pos: usize,
    line: usize,
}

impl Decoder<'_, '_> {
    fn reg(&self, c: &mut Cursor<'_>) -> Parsed<usize> {
        self.body
            .registers
            .get(c.name('%')?)
            .copied()
            .ok_or_else(|| "unknown register".into())
    }

    fn label(&self, c: &mut Cursor<'_>) -> Parsed<usize> {
        self.body
            .labels
            .get(c.name('%')?)
            .copied()
            .ok_or_else(|| "unknown label".into())
    }

    fn value(&mut self, c: &mut Cursor<'_>, ty: Ty) -> Parsed<Val> {
        if c.0.trim_start().starts_with('%') {
            let reg = self.reg(c)?;
            self.uses.push(Use {
                reg,
                ty,
                block: self.block,
                pos: self.pos,
                line: self.line,
            });
            return Ok(Val::Reg(reg));
        }
        let s = c.next()?;
        match (ty, s) {
            (Ty::Ptr, "null") | (Ty::Int(1), "false") => Ok(Val::Imm(0)),
            (Ty::Int(1), "true") => Ok(Val::Imm(1)),
            (Ty::Int(w), _) => {
                let v = s
                    .parse::<i128>()
                    .map_err(|_| "invalid integer or unsupported constant")?;
                if v < -(1i128 << (w - 1)) || v >= 1i128 << w {
                    return Err("constant outside integer range".into());
                }
                Ok(Val::Imm(v as u64 & (u64::MAX >> (64 - w))))
            }
            _ => Err("unsupported constant".into()),
        }
    }

    fn typed(&mut self, c: &mut Cursor<'_>) -> Parsed<(Ty, Val)> {
        let t = c.ty()?;
        Ok((t, self.value(c, t)?))
    }

    fn pointer(&mut self, c: &mut Cursor<'_>) -> Parsed<Val> {
        c.expect("ptr")?;
        self.value(c, Ty::Ptr)
    }

    fn define(&mut self, dst: Option<usize>, ty: Ty) -> Parsed<usize> {
        let d = dst.ok_or("missing result register")?;
        self.defs[d] = Some((ty, self.block, self.pos));
        Ok(d)
    }

    fn inst(&mut self, line: &str) -> Parsed<Inst> {
        let mut c = Cursor(line);
        let dst = if line.starts_with('%') {
            let d = self.reg(&mut c)?;
            c.expect("=")?;
            Some(d)
        } else {
            None
        };
        if matches!(c.peek(), Some("tail" | "notail")) {
            c.next()?;
            if c.peek() != Some("call") {
                return Err("expected call".into());
            }
        }
        let op = c.next()?;
        if dst.is_some() && matches!(op, "ret" | "br" | "store") {
            return Err("void instruction has a result".into());
        }
        let ins = match op {
            "add" | "sub" | "mul" | "sdiv" | "udiv" | "srem" | "urem" | "and" | "or" | "xor"
            | "shl" | "ashr" | "lshr" => {
                while matches!(c.peek(), Some("nuw" | "nsw" | "exact" | "disjoint")) {
                    c.next()?;
                }
                let (t, x) = self.typed(&mut c)?;
                c.expect(",")?;
                let y = self.value(&mut c, t)?;
                Inst::Bin(self.define(dst, t)?, op.into(), t.integer()?, x, y)
            }
            "icmp" => {
                c.take("samesign");
                let pred = c.next()?;
                if !matches!(
                    pred,
                    "eq" | "ne" | "sgt" | "sge" | "slt" | "sle" | "ugt" | "uge" | "ult" | "ule"
                ) {
                    return Err("unknown comparison".into());
                }
                let (t, x) = self.typed(&mut c)?;
                c.expect(",")?;
                let y = self.value(&mut c, t)?;
                if t == Ty::Ptr && (!matches!(pred, "eq" | "ne") || ![x, y].contains(&Val::Imm(0)))
                {
                    return Err("only null pointer comparisons supported".into());
                }
                Inst::Cmp(self.define(dst, Ty::Int(1))?, pred.into(), t.bits(), x, y)
            }
            "zext" | "sext" | "trunc" => {
                while matches!(c.peek(), Some("nneg" | "nuw" | "nsw")) {
                    c.next()?;
                }
                let (from, x) = self.typed(&mut c)?;
                c.expect("to")?;
                let to = c.ty()?;
                let (a, b) = (from.integer()?, to.integer()?);
                if a == b || (op == "trunc") != (a > b) {
                    return Err("invalid cast widths".into());
                }
                Inst::Cast(self.define(dst, to)?, op.into(), a, x, b)
            }
            "select" => {
                c.expect("i1")?;
                let cond = self.value(&mut c, Ty::Int(1))?;
                c.expect(",")?;
                let (t, x) = self.typed(&mut c)?;
                c.expect(",")?;
                let (other, y) = self.typed(&mut c)?;
                if t != other {
                    return Err("select types differ".into());
                }
                Inst::Select(self.define(dst, t)?, cond, x, y)
            }
            "phi" => {
                let t = c.ty()?;
                let mut pairs = Vec::new();
                loop {
                    c.expect("[")?;
                    let v = self.value(&mut c, t)?;
                    c.expect(",")?;
                    let pred = self.label(&mut c)?;
                    if matches!(v, Val::Reg(_)) {
                        let u = self.uses.last_mut().ok_or("missing phi use")?;
                        u.block = pred;
                        u.pos = usize::MAX;
                    }
                    c.expect("]")?;
                    pairs.push((pred, v));
                    if !c.take(",") {
                        break;
                    }
                }
                Inst::Phi(self.define(dst, t)?, pairs)
            }
            "alloca" => {
                let (bytes, _) = c.storage()?;
                c.memory_suffix()?;
                Inst::Alloca(self.define(dst, Ty::Ptr)?, bytes)
            }
            "load" => {
                let t = c.ty()?;
                t.bytes()?;
                c.expect(",")?;
                let p = self.pointer(&mut c)?;
                c.memory_suffix()?;
                Inst::Load(self.define(dst, t)?, t.bits(), p)
            }
            "store" => {
                let (t, v) = self.typed(&mut c)?;
                t.bytes()?;
                c.expect(",")?;
                let p = self.pointer(&mut c)?;
                c.memory_suffix()?;
                Inst::Store(t.bits(), v, p)
            }
            "getelementptr" => {
                while matches!(c.peek(), Some("inbounds" | "nuw" | "nusw")) {
                    c.next()?;
                }
                let (mut stride, elem) = c.storage()?;
                c.expect(",")?;
                let p = self.pointer(&mut c)?;
                c.expect(",")?;
                let (mut t, mut i) = self.typed(&mut c)?;
                if c.take(",") {
                    t.integer()?;
                    if i != Val::Imm(0) {
                        return Err("expected zero array base index".into());
                    }
                    stride = elem.ok_or("expected array")?;
                    (t, i) = self.typed(&mut c)?;
                }
                Inst::Gep(self.define(dst, Ty::Ptr)?, p, stride, t.integer()?, i)
            }
            "call" => {
                c.take("fastcc");
                c.attributes()?;
                let ret = c.ret_ty()?;
                let name = c.name('@')?;
                if let Some(intrinsic) = name.strip_prefix("llvm.") {
                    let (kind, width) =
                        intrinsic.split_once(".i").ok_or("unsupported intrinsic")?;
                    let w = ret.integer()?;
                    if !matches!(kind, "smax" | "smin" | "umax" | "umin")
                        || width.parse::<u32>() != Ok(w)
                    {
                        return Err("unsupported intrinsic or invalid width".into());
                    }
                    c.expect("(")?;
                    let mut args = [Val::Imm(0); 2];
                    for (idx, value) in args.iter_mut().enumerate() {
                        if idx != 0 {
                            c.expect(",")?;
                        }
                        if c.ty()? != ret {
                            return Err("intrinsic argument type mismatch".into());
                        }
                        c.attributes()?;
                        *value = self.value(&mut c, ret)?;
                    }
                    c.expect(")")?;
                    if c.0.trim_start().starts_with('#') {
                        c.next()?;
                    }
                    c.end()?;
                    return Ok(Inst::Bin(
                        self.define(dst, ret)?,
                        kind.into(),
                        w,
                        args[0],
                        args[1],
                    ));
                }
                let &(id, sig) = self.signatures.get(name).ok_or("unresolved call")?;
                if sig.ret != ret {
                    return Err("call result type mismatch".into());
                }
                c.expect("(")?;
                let mut args = Vec::new();
                for &(_, t) in &sig.args {
                    if !args.is_empty() {
                        c.expect(",")?;
                    }
                    if c.ty()? != t {
                        return Err("call argument type mismatch".into());
                    }
                    c.attributes()?;
                    args.push(self.value(&mut c, t)?);
                }
                c.expect(")")?;
                if c.0.trim_start().starts_with('#') {
                    c.next()?;
                }
                if ret != Ty::Void {
                    self.define(dst, ret)?;
                } else if dst.is_some() {
                    return Err("void call has result".into());
                }
                Inst::Call(dst, id, args)
            }
            "ret" => {
                let t = c.ret_ty()?;
                if t != self.body.sig.ret {
                    return Err("return type mismatch".into());
                }
                Inst::Ret(if t == Ty::Void {
                    None
                } else {
                    Some(self.value(&mut c, t)?)
                })
            }
            "br" => {
                if c.take("label") {
                    Inst::Br(self.label(&mut c)?)
                } else {
                    c.expect("i1")?;
                    let v = self.value(&mut c, Ty::Int(1))?;
                    c.expect(",")?;
                    c.expect("label")?;
                    let a = self.label(&mut c)?;
                    c.expect(",")?;
                    c.expect("label")?;
                    Inst::Cond(v, a, self.label(&mut c)?)
                }
            }
            _ => return Err("unsupported instruction".into()),
        };
        c.end()?;
        Ok(ins)
    }
}

// Test dominance by removing one candidate definition block and checking reachability.
// The block limit bounds cost, including for irreducible control flow.
fn reachable(edges: &[Vec<usize>], excluded: usize) -> Vec<bool> {
    let mut seen = vec![false; edges.len()];
    let mut work = vec![0];
    while let Some(block) = work.pop() {
        if block != excluded && !seen[block] {
            seen[block] = true;
            work.extend(edges[block].iter().copied());
        }
    }
    seen
}

impl Decoder<'_, '_> {
    fn decode(mut self) -> Parsed<Function> {
        let mut blocks = Vec::new();
        let mut edges = vec![vec![]; self.body.blocks.len()];
        let mut preds = vec![BTreeSet::new(); self.body.blocks.len()];
        for (i, lines) in self.body.blocks.iter().enumerate() {
            self.block = i;
            let mut out = Vec::new();
            let mut phi_ok = i != 0;
            for (pos, &(n, line)) in lines.iter().enumerate() {
                self.pos = pos;
                self.line = n;
                let ins = self.inst(line).map_err(|s| format!("line {n}: {s}"))?;
                if matches!(ins, Inst::Phi(..)) {
                    if !phi_ok {
                        return Err(format!("line {n}: misplaced phi"));
                    }
                } else {
                    phi_ok = false;
                }
                let term = match ins {
                    Inst::Br(a) => {
                        edges[i].push(a);
                        true
                    }
                    Inst::Cond(_, a, b) => {
                        edges[i].extend([a, b]);
                        true
                    }
                    Inst::Ret(_) => true,
                    _ => false,
                };
                if term != (pos + 1 == lines.len()) {
                    return Err(format!("line {n}: expected one final terminator"));
                }
                out.push(ins);
            }
            for &succ in &edges[i] {
                preds[succ].insert(i);
            }
            blocks.push(out);
        }
        if !preds[0].is_empty() || reachable(&edges, usize::MAX).contains(&false) {
            return Err("back edge to entry or unreachable block".into());
        }
        for (i, block) in blocks.iter().enumerate() {
            for ins in block {
                if let Inst::Phi(_, pairs) = ins {
                    let keys = pairs.iter().map(|p| p.0).collect::<BTreeSet<_>>();
                    if keys != preds[i] || keys.len() != pairs.len() {
                        return Err("phi does not match predecessors".into());
                    }
                }
            }
        }
        let mut bypass = vec![None; blocks.len()];
        for u in self.uses {
            let (t, b, pos) = self.defs[u.reg].ok_or("undefined register")?;
            if u.ty != t {
                return Err(format!("line {}: register type mismatch", u.line));
            }
            if u.reg < self.body.sig.args.len() {
                continue;
            }
            if (u.block == b && pos >= u.pos)
                || (u.block != b && bypass[b].get_or_insert_with(|| reachable(&edges, b))[u.block])
            {
                return Err(format!("line {}: definition does not dominate use", u.line));
            }
        }
        let sig = &self.body.sig;
        Ok(Function {
            name: sig.name.into(),
            args: sig.args.iter().map(|a| a.1.bits()).collect(),
            ret: sig.ret.bits(),
            regs: self.body.registers.len(),
            blocks,
        })
    }
}

/// Parse and validate scalar Clang assembly. Reject unsupported constructs before emission.
pub fn parse(input: &str) -> Parsed<Module> {
    if input.len() > 8 * 1024 * 1024 {
        return Err("module too large".into());
    }
    let mut bodies = Vec::new();
    let mut current = None;
    let mut lines = Vec::new();
    let mut instructions = 0;
    for (idx, raw) in input.lines().enumerate() {
        let n = idx + 1;
        if raw.len() > 65536 {
            return Err(format!("line {n}: line too long"));
        }
        let line = raw.split(';').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        if line == "}" {
            let sig = current
                .take()
                .ok_or_else(|| format!("line {n}: unexpected closing brace"))?;
            bodies.push(collect(sig, &lines)?);
            lines.clear();
        } else if current.is_some() {
            instructions += 1;
            if instructions > 65536 {
                return Err("too many instructions".into());
            }
            let s = line.split(", !").next().unwrap_or_default().trim_end();
            lines.push((n, s));
        } else if line.starts_with("define ") {
            if bodies.len() >= 1024 {
                return Err("too many functions".into());
            }
            current = Some(header(line).map_err(|s| format!("line {n}: {s}"))?);
        } else if line.starts_with("target datalayout") {
            let layout = line.split('"').nth(1).ok_or("invalid target layout")?;
            if !layout.starts_with("e-")
                || layout.split('-').any(|f| {
                    (f.starts_with("p:") || f.starts_with("p0:"))
                        && f.split(':').nth(1) != Some("64")
                })
            {
                return Err("requires little-endian 64-bit layout".into());
            }
        } else if ![
            "source_filename ",
            "target triple ",
            "attributes ",
            "declare ",
            "!",
        ]
        .iter()
        .any(|p| line.starts_with(p))
        {
            return Err(format!("line {n}: unsupported module item"));
        }
    }
    if current.is_some() || bodies.is_empty() {
        return Err("missing or incomplete function".into());
    }
    let mut signatures = BTreeMap::new();
    for (i, body) in bodies.iter().enumerate() {
        if signatures.insert(body.sig.name, (i, &body.sig)).is_some() {
            return Err("duplicate function".into());
        }
    }
    let mut functions = Vec::new();
    for body in &bodies {
        let mut defs = vec![None; body.registers.len()];
        for (i, &(_, ty)) in body.sig.args.iter().enumerate() {
            defs[i] = Some((ty, 0, 0));
        }
        functions.push(
            Decoder {
                body,
                signatures: &signatures,
                defs,
                uses: Vec::new(),
                block: 0,
                pos: 0,
                line: 0,
            }
            .decode()?,
        );
    }
    Ok(Module { functions })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn implicit_entry_and_forward_reference() {
        let m = parse(
            "define i32 @sum(i32 noundef %0) {
            br label %2
            2:
            %3 = phi i32 [ 0, %1 ], [ %4, %2 ]
            %4 = add nsw i32 %3, 1
            %5 = icmp eq i32 %4, %0
            br i1 %5, label %6, label %2, !llvm.loop !4
            6:
            ret i32 %4
        }",
        )
        .unwrap();
        assert_eq!(m.functions[0].regs, 4);
        assert_eq!(m.functions[0].blocks.len(), 3);
    }

    #[test]
    fn rejects_invalid_cfg_and_ssa() {
        for body in [
            "br label %unknown",
            "ret i32 %missing",
            "ret i32 %a\n%a = add i32 1, 2",
            "%a = add i32 %a, 1\nret i32 %a",
            "%a = sub i8 1, 2\nret i32 %a",
            "%a = add i32 1, 2\n%a = sub i32 1, 2\nret i32 %a",
            "br label %b\nb:\n%a = phi i32 [ 0, %b ]\nret i32 %a",
            "br i1 true, label %b, label %c\nb:\n%a = sub i32 2, 1\nbr label %c\nc:\nret i32 %a",
            "ret i32 poison",
            "ret i32 4294967296",
            "ret i32 0\nret i32 1",
            "%p = alloca i32\nret i32 %p",
            "%v = call i32 @missing()\nret i32 %v",
            "%v = call i32 @f(i32 0)\nret i32 %v",
            "%v = load volatile i32, ptr null\nret i32 %v",
            "ret i32 0 trailing",
        ] {
            assert!(
                parse(&format!("define i32 @f() {{\n{body}\n}}")).is_err(),
                "{body}"
            );
        }
    }

    #[test]
    fn fixed_array_and_intrinsic() {
        let m = parse(
            "define i32 @read(i32 %a) {
            %array = alloca [4 x i32], align 16
            %p = getelementptr inbounds [4 x i32], ptr %array, i64 0, i64 3
            store i32 %a, ptr %p, align 4
            %n = load i32, ptr %p, align 4
            %r = tail call i32 @llvm.smax.i32(i32 %n, i32 0)
            ret i32 %r
        }",
        )
        .unwrap();
        let b = &m.functions[0].blocks[0];
        assert!(matches!(b[0], Inst::Alloca(_, 16)));
        assert!(matches!(b[1], Inst::Gep(_, _, 4, 64, Val::Imm(3))));
        assert!(matches!(&b[4],Inst::Bin(_,op,32,_,_) if op=="smax"));
    }
}
