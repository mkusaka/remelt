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

// Identify a field by the allocation register and byte offset, independent
// of the GEP chain used to reach it. Track every occupied byte. At most eight
// map entries per store, even for a sparsely accessed array.
#[derive(Clone, Copy)]
struct Location {
    root: usize,
    offset: u32,
    size: usize,
}

impl Location {
    fn window(self, width: u32) -> Option<std::ops::Range<u32>> {
        let end = self.offset.checked_add(width.div_ceil(8))?;
        (end as usize <= self.size).then_some(self.offset..end)
    }
}

// A call-free straight-line function can forward an initialized load only
// when every overlapping store describes exactly the same field. Reject
// the entire plan before modifying any instruction if an address escapes.
pub fn promote(module: &mut Module) -> usize {
    use crate::Val::Reg;
    use std::collections::BTreeMap;
    if module.functions.iter().any(|f| {
        f.blocks.iter().flatten().any(|i| {
            matches!(
                i,
                Call(..)
                    | Invoke(..)
                    | RaiseTo(..)
                    | Indirect(..)
                    | StackArray(..)
                    | StackSave(..)
                    | StackRestore(..)
            )
        })
    }) {
        return 0;
    }
    let mut count = 0;
    // A later Instance call may observe the next allocation ID. Defer
    // removal until every dynamic allocation in the module is private.
    let mut private = Vec::new();
    let allocations = module
        .functions
        .iter()
        .flat_map(|f| f.blocks.iter().flatten())
        .filter(|i| matches!(i, Alloca(..) | Malloc(..) | Calloc(..) | Realloc(..)))
        .count();
    'function: for (id, f) in module.functions.iter_mut().enumerate() {
        if f.blocks.len() != 1 {
            continue;
        }
        let mut slots: Vec<Option<Location>> = vec![None; f.regs];
        let mut bytes = BTreeMap::new();
        let mut rewrites = Vec::new();
        let mut total = 0;
        for (i, inst) in f.blocks[0].iter().enumerate() {
            let escapes = |v| matches!(v,Reg(r) if slots[r].is_some());
            match *inst {
                Alloca(d, n) if (1..=4096).contains(&n) => {
                    total += n;
                    if total > 1024 * 1024 {
                        continue 'function;
                    }
                    slots[d] = Some(Location {
                        root: d,
                        offset: 0,
                        size: n,
                    });
                    rewrites.push((i, Nop));
                }
                Gep(d, Reg(base), stride, width, Imm(index)) => {
                    let Some(loc) = slots[base] else {
                        continue 'function;
                    };
                    let Ok(off) = gep(u64::from(loc.offset), stride, width, index) else {
                        continue 'function;
                    };
                    if off > loc.size as u64 {
                        continue 'function;
                    }
                    slots[d] = Some(Location {
                        offset: off as u32,
                        ..loc
                    });
                    rewrites.push((i, Nop));
                }
                Store(w, v, Reg(p)) if !escapes(v) => {
                    let Some(loc) = slots[p] else {
                        continue 'function;
                    };
                    // A direct store must still initialize the entire scalar slot.
                    // Only explicit field addresses admit narrower writes.
                    if p == loc.root && w.div_ceil(8) as usize != loc.size {
                        continue 'function;
                    }
                    let Some(window) = loc.window(w) else {
                        continue 'function;
                    };
                    for at in window {
                        if let Some((start, width, _)) =
                            bytes.insert((loc.root, at), (loc.offset, w, v))
                            && (start != loc.offset || width != w)
                        {
                            continue 'function;
                        }
                    }
                    rewrites.push((i, Nop));
                }
                Load(d, w, Reg(p)) => {
                    let Some(loc) = slots[p] else {
                        continue 'function;
                    };
                    let Some(&(start, width, v)) = bytes.get(&(loc.root, loc.offset)) else {
                        continue 'function;
                    };
                    if start != loc.offset || width != w {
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
        for (idx, inst) in rewrites {
            if matches!(f.blocks[0][idx], Alloca(..)) {
                private.push((id, idx));
            } else {
                f.blocks[0][idx] = inst;
                count += 1;
            }
        }
    }
    if private.len() == allocations {
        count += private.len();
        for (id, idx) in private {
            module.functions[id].blocks[0][idx] = Nop;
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

/// Choose a zero-filling allocator for malloc calls in a closed module.
/// This is an explicit allocation policy, never implied by optimization.
/// Stack allocation, lifetime checks and realloc growth remain unchanged.
pub fn zero_malloc(module: &mut Module) -> usize {
    let mut changes = 0;
    for inst in module
        .functions
        .iter_mut()
        .flat_map(|f| f.blocks.iter_mut().flatten())
    {
        if let Malloc(dst, size) = *inst {
            *inst = Calloc(dst, Imm(1), size);
            changes += 1;
        }
    }
    changes
}
