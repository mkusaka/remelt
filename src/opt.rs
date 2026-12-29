//! Local constant folding. Preserve instruction counts and leave traps in place.
use crate::{Inst::*, Module, Val::Imm, runtime::*};
pub fn fold(module: &mut Module) -> usize {
    let mut count = 0;
    for inst in module
        .functions
        .iter_mut()
        .flat_map(|f| f.blocks.iter_mut().flatten())
    {
        let (d, value) = match inst {
            Fma(d, w, Imm(a), Imm(b), Imm(c)) => (*d, fma(*w, *a, *b, *c)),
            Unary(d, op, w, Imm(a)) => (*d, unary(op, *w, *a)),
            Bin(d, op, w, Imm(a), Imm(b)) => (*d, bin(op, *w, *a, *b)),
            Cmp(d, op, w, Imm(a), Imm(b)) => (*d, cmp(op, *w, *a, *b)),
            Cast(d, op, w, Imm(a), out) => (*d, cast(op, *w, *a, *out)),
            Cond(Imm(c), a, b) => {
                *inst = Br(if *c != 0 { *a } else { *b });
                count += 1;
                continue;
            }
            _ => continue,
        };
        if let Ok(v) = value {
            *inst = Select(d, Imm(1), Imm(v), Imm(v));
            count += 1;
        }
    }
    count
}

// Eliminate private scalar slots only in call-free single-block modules.
// All memory operations must refer directly to slots. No address may be
// observed, stored as a value or returned. Reject the entire rewrite if
// any read lacks a preceding write of the same width.
pub fn promote(module: &mut Module) -> usize {
    use crate::Val::Reg;
    if module.functions.iter().any(|f| {
        f.blocks.len() != 1
            || f.blocks[0]
                .iter()
                .any(|i| matches!(i, Call(..) | Indirect(..)))
    }) {
        return 0;
    }
    let mut count = 0;
    'function: for f in &mut module.functions {
        let mut slots = vec![None; f.regs];
        let mut rewrites = Vec::new();
        for (i, inst) in f.blocks[0].iter().enumerate() {
            let escapes = |v| matches!(v,Reg(r) if slots[r].is_some());
            match *inst {
                Alloca(d, n) if (1..=8).contains(&n) => {
                    slots[d] = Some((n, None));
                    rewrites.push((i, Nop));
                }
                Store(w, v, Reg(p)) if !escapes(v) => {
                    let Some((bytes, value)) = &mut slots[p] else {
                        continue 'function;
                    };
                    if *bytes != w.div_ceil(8) as usize {
                        continue 'function;
                    }
                    *value = Some((w, v));
                    rewrites.push((i, Nop));
                }
                Load(d, w, Reg(p)) => {
                    let Some((_, Some((width, v)))) = slots[p] else {
                        continue 'function;
                    };
                    if w != width {
                        continue 'function;
                    }
                    rewrites.push((i, Select(d, Imm(1), v, v)));
                }
                Bin(_, _, _, a, b) | Cmp(_, _, _, a, b) if !escapes(a) && !escapes(b) => (),
                Select(_, c, a, b) if !escapes(c) && !escapes(a) && !escapes(b) => (),
                Fma(_, _, a, b, c) if !escapes(a) && !escapes(b) && !escapes(c) => (),
                Unary(_, _, _, a) if !escapes(a) => (),
                Cast(_, _, _, a, _) if !escapes(a) => (),
                Ret(v) if !v.is_some_and(escapes) => (),
                Nop => (),
                _ => continue 'function,
            }
        }
        count += rewrites.len();
        for (idx, inst) in rewrites {
            f.blocks[0][idx] = inst
        }
    }
    count
}

// One pass over SSA definitions. Unknown PHIs and loop-carried values keep
// the full interval. Keep producers and branch edges even for constant results
// so preceding traps, PHI labels and block charges cannot be discarded.
pub fn narrow_unsigned(module: &mut Module) -> usize {
    use crate::Val::Reg;
    let mut changed = 0;
    for f in &mut module.functions {
        let mut high = vec![u64::MAX; f.regs];
        for (dst, width) in f.args.iter().enumerate() {
            high[dst] = mask(*width);
        }
        for inst in f.blocks.iter_mut().flatten() {
            match *inst {
                Bin(dst, ref op, w, _, Imm(k)) | Bin(dst, ref op, w, Imm(k), _) if op == "and" => {
                    high[dst] = k & mask(w);
                }
                Cast(dst, ref op, w, _, out) if op == "zext" || op == "trunc" => {
                    high[dst] = mask(w.min(out));
                }
                Cmp(dst, ref op, _, Reg(r), Imm(k)) if high[r] < k => {
                    let bit = match op.as_str() {
                        "ult" | "ule" | "ne" => 1,
                        "uge" | "ugt" | "eq" => 0,
                        _ => continue,
                    };
                    *inst = Select(dst, Imm(1), Imm(bit), Imm(bit));
                    changed += 1;
                }
                _ => (),
            }
        }
    }
    changed
}
