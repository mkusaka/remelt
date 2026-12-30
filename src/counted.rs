//! Collapse a single self-edge with a power-of-two stride induction variable.
//! Other loops keep the normal backedge and per-block fuel check.
use super::{Inst, expr, scalar};
use crate::{Function, Val};
use std::fmt::Write;

pub(super) struct Counted {
    counter: usize,
    limit: Val,
    width: u32,
    down: bool,
    shift: u32,
    post: bool,
    exit: usize,
}

// Only total, side-effect-free operations may move past a fuel check.
// Also reject any bound defined inside the loop, including other PHIs.
fn invariant(inst: &Inst, limit: Val, reads: bool) -> bool {
    use Inst::*;
    let dst = match inst {
        Nop => return true,
        Phi(d, _) | Select(d, ..) => d,
        Gep(d, ..) | Load(d, ..) if reads => d,
        Bin(d, op, ..) if matches!(op.as_str(), "add" | "sub" | "mul" | "and" | "or" | "xor") => d,
        Bin(d, op, w, _, Val::Imm(k))
            if matches!(op.as_str(), "shl" | "lshr" | "ashr") && *k < u64::from(*w) =>
        {
            d
        }
        Cmp(d, op, ..)
            if matches!(
                op.as_str(),
                "eq" | "ne" | "ult" | "ule" | "ugt" | "uge" | "slt" | "sle" | "sgt" | "sge"
            ) =>
        {
            d
        }
        Cast(d, op, ..) if matches!(op.as_str(), "trunc" | "sext" | "zext") => d,
        _ => return false,
    };
    limit != Val::Reg(*dst)
}

pub(super) fn recognize(b: usize, body: &[Inst]) -> Option<Counted> {
    analyze(b, body, false)
}

fn analyze(b: usize, body: &[Inst], reads: bool) -> Option<Counted> {
    use Val::{Imm, Reg};
    // Peel the final iteration so all registers, including PHI sources,
    // keep the values visible on the exit edge. Bound that duplication.
    if body.len() > 64 {
        return None;
    }
    let [
        ops @ ..,
        Inst::Cmp(c, pred, w, x, y),
        Inst::Cond(Reg(cond), yes, no),
    ] = body
    else {
        return None;
    };
    if c != cond || yes == no || !(1..=64).contains(w) {
        return None;
    }
    let exit = match pred.as_str() {
        "eq" if *no == b => *yes,
        "ne" if *yes == b => *no,
        _ => return None,
    };
    for inst in ops {
        let Inst::Phi(counter, incoming) = inst else {
            break;
        };
        let Some((_, Reg(step))) = incoming.iter().find(|(p, _)| *p == b) else {
            continue;
        };
        let Some(Inst::Bin(_, op, width, Reg(src), Imm(delta))) = ops
            .iter()
            .find(|inst| matches!(inst, Inst::Bin(d, ..) if d == step))
        else {
            continue;
        };
        if width != w || src != counter || !matches!(op.as_str(), "add" | "sub") {
            continue;
        }
        let neg = delta.wrapping_neg() & crate::runtime::mask(*w);
        let (down, shift) = if delta.is_power_of_two() {
            (op == "sub", delta.trailing_zeros())
        } else if neg.is_power_of_two() {
            // Clang also expresses a decrement as add -stride.
            (op == "add", neg.trailing_zeros())
        } else {
            continue;
        };
        if shift >= *w {
            continue;
        }
        for (observed, limit) in [(*x, *y), (*y, *x)] {
            let post = observed == Reg(*step);
            if (post || observed == Reg(*counter))
                && body[..body.len() - 1]
                    .iter()
                    .all(|i| invariant(i, limit, reads))
            {
                return Some(Counted {
                    counter: *counter,
                    limit,
                    width: *w,
                    down,
                    shift,
                    post,
                    exit,
                });
            }
        }
    }
    None
}

impl Counted {
    pub(super) fn emit(
        &self,
        out: &mut String,
        f: &Function,
        b: usize,
        plan: &super::Plan,
    ) -> Result<(), String> {
        let body = &f.blocks[b];
        let cost = body.len();
        let mut a = expr(Val::Reg(self.counter));
        let mut z = expr(self.limit);
        if self.down {
            std::mem::swap(&mut a, &mut z);
        }
        // A power-of-two step never changes the low bits. Different
        // residues cannot meet, even through wraparound. The upper bits
        // otherwise form a unit-step counter in a smaller ring.
        let shift = self.shift;
        if shift != 0 {
            writeln!(out,"if ({a} ^ {z}) & mask({shift}) != 0 {{ *fuel %= {cost}; return Err(\"out of fuel\"); }}").unwrap();
            a = format!("{a} >> {shift}");
            z = format!("({z} >> {shift})");
        }
        // Work with taken backedges rather than the trip count. The latter
        // can be 2^64. It fits u64 only after the budget check succeeds.
        writeln!(
            out,
            "let backedges={z}.wrapping_sub({a}).wrapping_sub({}) & mask({});",
            u64::from(self.post),
            self.width - shift
        )
        .unwrap();
        writeln!(
            out,
            "if backedges >= *fuel / {cost} {{ *fuel %= {cost}; return Err(\"out of fuel\"); }}"
        )
        .unwrap();
        writeln!(out, "*fuel -= (backedges + 1) * {cost};").unwrap();
        let mut iteration = String::new();
        for op in &body[..cost - 1] {
            if !matches!(op, Inst::Phi(..)) {
                scalar(&mut iteration, op).unwrap();
            }
        }
        out.push_str("for _ in 0..backedges {\n");
        out.push_str(&iteration);
        super::assign_phis(out, f, b, b)?;
        out.push_str("}\n");
        out.push_str(&iteration);
        super::edge(out, f, b, self.exit, plan)
    }
}

// A speculative path for an immutable, consecutive stream. A failed range
// or budget guard falls through to the exact original instruction order.
pub(super) fn emit_stream(out: &mut String, f: &Function, b: usize) -> Result<(), String> {
    use Val::Reg;
    let body = &f.blocks[b];
    let Some(count) = analyze(b, body, true) else {
        return Ok(());
    };
    if count.down || count.shift != 0 || !count.post || count.width != 64 {
        return Ok(());
    }
    let mut memory = body
        .iter()
        .filter(|i| matches!(i, Inst::Gep(..) | Inst::Load(..)));
    // Both streams must use the same induction variable, but may have
    // different widths and overlapping or identical immutable base ranges.
    let pair = |address: &Inst, load: &Inst| {
        let (Inst::Gep(ptr, Reg(base), stride, 64, Reg(index)), Inst::Load(_, width, Reg(addr))) =
            (address, load)
        else {
            return None;
        };
        (*base < f.args.len()
            && *index == count.counter
            && ptr == addr
            && matches!(width, 8 | 16 | 32 | 64)
            && *stride == (*width / 8) as usize)
            .then_some((*ptr, *base, *stride))
    };
    let (Some(a), Some(x)) = (memory.next(), memory.next()) else {
        return Ok(());
    };
    let Some((ptr, base, stride)) = pair(a, x) else {
        return Ok(());
    };
    let second = match (memory.next(), memory.next(), memory.next()) {
        (None, None, None) => None,
        (Some(b), Some(y), None) => {
            let Some(stream) = pair(b, y) else {
                return Ok(());
            };
            Some(stream)
        }
        _ => return Ok(()),
    };
    let cost = body.len();
    let limit = expr(count.limit);
    let index = count.counter;
    writeln!(out,"if let Some((last,rest))=view_stream::<{stride}>(bytes,r[{base}],r[{index}],{limit}).and_then(|s|s.split_last()) {{").unwrap();
    if let Some((_, base, stride)) = second {
        writeln!(out,"if let Some((last2,rest2))=view_stream::<{stride}>(bytes,r[{base}],r[{index}],{limit}).and_then(|s|s.split_last()) {{").unwrap();
    }
    // At most MEMORY_LIMIT chunks of at most 64 instructions.
    writeln!(
        out,
        "if let Some(left)=fuel.checked_sub((rest.len() as u64 + 1) * {cost}) {{ *fuel=left;"
    )
    .unwrap();
    let mut iteration = String::new();
    for op in &body[..cost - 1] {
        match op {
            Inst::Phi(..) => (),
            // The guard proves every displacement stays within this allocation.
            Inst::Gep(ptr, Reg(base), stride, ..) => writeln!(
                iteration,
                "r[{ptr}]=r[{base}].wrapping_add(r[{index}].wrapping_mul({stride}));"
            )
            .unwrap(),
            Inst::Load(d, width, Reg(addr)) => {
                let chunk = if *addr == ptr { "chunk" } else { "chunk2" };
                writeln!(
                    iteration,
                    "r[{d}]=u{width}::from_le_bytes(*{chunk}) as u64;"
                )
                .unwrap()
            }
            _ => scalar(&mut iteration, op).unwrap(),
        }
    }
    if second.is_some() {
        // Both split_last calls use [index, limit); zip cannot truncate.
        out.push_str("for (chunk,chunk2) in rest.iter().zip(rest2) {\n");
    } else {
        out.push_str("for chunk in rest {\n");
    }
    out.push_str(&iteration);
    super::assign_phis(out, f, b, b)?;
    out.push_str("}\nlet chunk=last;\n");
    if second.is_some() {
        out.push_str("let chunk2=last2;\n");
    }
    out.push_str(&iteration);
    super::assign_phis(out, f, b, count.exit)?;
    writeln!(out, "pc={};continue;}}}}", count.exit).unwrap();
    if second.is_some() {
        out.push_str("}\n");
    }
    Ok(())
}

// Merge a straight-line run of byte loads into one checked window. The
// first access is at the base. Once that byte is valid, small nonnegative
// offsets cannot overflow a guest GEP, even for an out-of-bounds load.
// Only total scalar operations may be interleaved with the reads.
pub(super) fn emit_window(out: &mut String, body: &[Inst]) -> usize {
    use Val::{Imm, Reg};
    let Some(start) = body.iter().position(|op| matches!(op, Inst::Load(..))) else {
        return 0;
    };
    let Inst::Load(_, 8, Reg(base)) = body[start] else {
        return 0;
    };
    let mut ptr = base;
    let mut offset = 0;
    let mut high = 0;
    let mut end = start;
    for op in body[start..].iter().take(256) {
        match op {
            Inst::Load(_, 8, Reg(p)) if *p == ptr => high = high.max(offset),
            Inst::Gep(d, Reg(p), 1, 64, Imm(n)) if *p == base && *n <= 64 => {
                ptr = *d;
                offset = *n;
            }
            _ if invariant(op, Imm(0), false) => (),
            _ => break,
        }
        end += 1;
    }
    if high == 0 {
        return 0;
    }
    // Leave any checked operations before the first load in place.
    if !body[..start].iter().all(|op| invariant(op, Imm(0), false)) {
        return 0;
    }
    offset = 0;
    for (i, op) in body[..end].iter().enumerate() {
        if i == start {
            writeln!(
                out,
                "let window=view_window::<{}>(bytes,r[{base}])?;",
                high + 1
            )
            .unwrap();
        }
        match op {
            Inst::Phi(..) => (),
            Inst::Load(d, ..) => writeln!(out, "r[{d}]=u64::from(window[{offset}]);").unwrap(),
            Inst::Gep(d, _, _, _, Imm(n)) => {
                offset = *n;
                writeln!(out, "r[{d}]=r[{base}].wrapping_add({n});").unwrap();
            }
            _ => scalar(out, op).unwrap(),
        }
    }
    end
}

// Skip groups of independent early-exit tests in a header/latch loop.
// Always execute the final or first stopping iteration normally, so the
// original PHIs, result registers and edge-specific charges stay visible.
pub(super) fn emit_scan(out: &mut String, f: &Function, from: usize, b: usize) {
    let [head @ .., Inst::Cond(test, yes, no)] = &f.blocks[b][..] else {
        return;
    };
    // Emit once on the external edge, after its PHIs. The scalar tail
    // must not probe the same stopping chunk on every backedge.
    if head.len() > 64
        || yes == no
        || !matches!(head.first(), Some(Inst::Phi(_, edges)) if edges.len() == 2)
        || !head.iter().any(|i| matches!(i, Inst::Load(..)))
    {
        return;
    }
    for (latch, go, stop) in [(*yes, "!=0", "==0"), (*no, "==0", "!=0")] {
        if from == latch {
            continue;
        }
        let tail = &f.blocks[latch];
        let Some(scan) = scan_body(head, tail, b, latch, *test) else {
            continue;
        };
        let cost = head.len() + 1 + tail.len();
        let count = scan.count;
        let mut bindings = String::new();
        let mut slices = String::new();
        let mut pattern = String::new();
        let mut iter = String::new();
        for (i, ptr) in scan.sources.iter().enumerate() {
            write!(bindings, "Some(s{i}),").unwrap();
            write!(slices, "view_stream::<16>(bytes,r[{ptr}],0,r[{count}]/16),").unwrap();
            if i == 0 {
                pattern.push_str("v0");
                iter.push_str("s0.iter()");
            } else {
                pattern = format!("({pattern},v{i})");
                write!(iter, ".zip(s{i})").unwrap();
            }
        }
        // Keep short scans scalar. For larger spans the first chunk
        // stops lane by lane, so early mismatches are evaluated once
        // before the ordinary path executes the stopping iteration.
        // Later chunks can advance only when all lanes continue.
        writeln!(
            out,
            "if r[{count}]>=64 {{ if let ({bindings})=({slices}) {{"
        )
        .unwrap();
        writeln!(out, "let mut skip=0u64;'chunks:for {pattern} in {iter} {{").unwrap();
        writeln!(
            out,
            "if skip+16>=r[{count}] || (skip+16)*{cost}>*fuel {{break;}}"
        )
        .unwrap();
        out.push_str("if skip==0 {for j in 0..16 {\n");
        out.push_str(&scan.head);
        writeln!(
            out,
            "if {}{stop} {{break 'chunks;}} skip+=1;}} continue;}}",
            expr(*test)
        )
        .unwrap();
        out.push_str("let mut all=true;for j in 0..16 {\n");
        out.push_str(&scan.head);
        writeln!(
            out,
            "all &= {}{go};}} if !all {{break;}} skip+=16;}}",
            expr(*test)
        )
        .unwrap();
        writeln!(out, "*fuel-=skip*{cost};r[{count}]-=skip;").unwrap();
        for p in scan.sources {
            writeln!(out, "r[{p}]+=skip;").unwrap();
        }
        out.push_str("}}\n");
        break;
    }
}

#[derive(Default)]
struct Scan {
    sources: Vec<usize>,
    count: usize,
    head: String,
}

fn scan_body(head: &[Inst], tail: &[Inst], b: usize, latch: usize, condition: Val) -> Option<Scan> {
    use Inst::*;
    use Val::{Imm, Reg};
    let [
        ops @ ..,
        Cmp(c, pred, 64, Reg(next), Imm(0)),
        Cond(Reg(test), yes, no),
    ] = tail
    else {
        return None;
    };
    if b == latch
        || c != test
        || yes == no
        || tail.len() > 64
        || !((pred == "eq" && *no == b) || (pred == "ne" && *yes == b))
    {
        return None;
    }
    let mut scan = Scan::default();
    let mut counter = None;
    let mut available = Vec::new();
    let mut phis = Vec::new();
    for op in head {
        // A speculative lane may read only constants and values computed
        // from that lane. No loop-carried scalar can enter the predicate.
        let local = |v: &Val| matches!(v, Imm(_)) || available.contains(v);
        let dst = match op {
            Phi(d, edges) => {
                let from = edges.iter().find(|(k, _)| *k == latch)?.1;
                phis.push((*d, from));
                continue;
            }
            Load(d, 8, Reg(p)) if scan.sources.len() < 4 && !scan.sources.contains(p) => {
                writeln!(scan.head, "r[{d}]=u64::from(v{}[j]);", scan.sources.len()).unwrap();
                scan.sources.push(*p);
                available.push(Reg(*d));
                continue;
            }
            Bin(d, _, _, x, y) | Cmp(d, _, _, x, y) if local(x) && local(y) => d,
            Cast(d, _, _, x, _) if local(x) => d,
            Select(d, c, x, y) if local(c) && local(x) && local(y) => d,
            Nop => continue,
            _ => return None,
        };
        if !invariant(op, Imm(0), false) {
            return None;
        }
        scalar(&mut scan.head, op).unwrap();
        available.push(Reg(*dst));
    }
    if !available.contains(&condition) {
        return None;
    }
    let mut advanced = Vec::new();
    for op in ops {
        match op {
            Bin(d, name, 64, Reg(p), Imm(k))
                if d == next
                    && phis.contains(&(*p, Reg(*d)))
                    && ((name == "add" && *k == u64::MAX) || (name == "sub" && *k == 1)) =>
            {
                counter = Some(*p)
            }
            Gep(d, Reg(p), 1, 64, Imm(1))
                if scan.sources.contains(p) && phis.contains(&(*p, Reg(*d))) =>
            {
                advanced.push(*p)
            }
            Nop => (),
            _ => return None,
        }
    }
    scan.count = counter?;
    if phis.len() != scan.sources.len() + 1 || !scan.sources.iter().all(|p| advanced.contains(p)) {
        return None;
    }
    Some(scan)
}
