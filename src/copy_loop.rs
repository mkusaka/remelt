// A forward do-while with two loop-carried pointers and an invariant
// destination bound. Match entire bodies so no effects can be skipped.
use crate::{Inst, Val};
use std::fmt::Write;

fn advances(inst: &Inst, from: usize, step: u64) -> Option<usize> {
    match *inst {
        Inst::Gep(d, Val::Reg(base), 1, 64, Val::Imm(n)) if base == from && n == step => Some(d),
        _ => None,
    }
}

pub(super) fn emit(out: &mut String, block: usize, insts: &[Inst]) -> Option<()> {
    use Inst::*;
    use Val::*;

    let [
        Phi(a, xs),
        Phi(b, ys),
        body @ ..,
        Cmp(flag, pred, 64, Reg(test), Reg(limit)),
        Cond(Reg(branch), back, exit),
    ] = insts
    else {
        return None;
    };
    if pred != "pult" || flag != branch || *back != block || *exit == block {
        return None;
    }
    let mut defs = vec![*a, *b, *flag];
    let (src, dst, step, next_src, next_dst, loads) = match body {
        [
            Load(v, w, Reg(src)),
            Store(width, Reg(value), Reg(dst)),
            inc_d,
            inc_s,
        ]
        | [
            inc_s,
            Load(v, w, Reg(src)),
            inc_d,
            Store(width, Reg(value), Reg(dst)),
        ] if w == width && v == value && matches!(*w, 8 | 16 | 32 | 64) => {
            let step = u64::from(*w / 8);
            defs.push(*v);
            (
                *src,
                *dst,
                step,
                advances(inc_s, *src, step)?,
                advances(inc_d, *dst, step)?,
                true,
            )
        }
        [
            Copy(Reg(dst), Reg(src), Imm(n), _),
            middle @ ..,
            inc_d,
            inc_s,
        ] if (1..=64).contains(n) => {
            let step = match middle {
                [] => *n,
                [half_d, half_s, Copy(Reg(to), Reg(from), Imm(size), _)]
                    if n == size
                        && advances(half_d, *dst, *n) == Some(*to)
                        && advances(half_s, *src, *n) == Some(*from) =>
                {
                    defs.extend([*to, *from]);
                    2 * n
                }
                _ => return None,
            };
            (
                *src,
                *dst,
                step,
                advances(inc_s, *src, step)?,
                advances(inc_d, *dst, step)?,
                false,
            )
        }
        _ => return None,
    };
    defs.extend([next_src, next_dst]);
    defs.sort_unstable();
    if defs.windows(2).any(|pair| pair[0] == pair[1])
        || defs.contains(limit)
        || *test != next_dst
        || src == dst
    {
        return None;
    }
    for (slot, incoming) in [(a, xs), (b, ys)] {
        let next = if *slot == src {
            next_src
        } else if *slot == dst {
            next_dst
        } else {
            return None;
        };
        let mut edges = incoming.iter().filter(|(pred, _)| *pred == block);
        if edges.next()?.1 != Reg(next) || edges.next().is_some() {
            return None;
        }
    }
    // Try once on entry. Rechecking the whole remaining source after
    // finding an uninitialized byte would make a failing scan quadratic.
    writeln!(
        out,
        "if fr.prev!={block} && r[{limit}].saturating_sub(r[{dst}])>{} {{",
        step * 2
    )
    .unwrap();
    let cost = insts.len() as u64 + if loads { 0 } else { step };
    writeln!(
        out,
        "let advance=copy_prefix(m,r[{src}],r[{dst}],r[{limit}],{step},{cost},{loads})?;"
    )
    .unwrap();
    writeln!(out, "r[{src}]+=advance; r[{dst}]+=advance;}}").unwrap();
    Some(())
}
