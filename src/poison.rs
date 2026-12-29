//! Track explicit PHI poison through the PHI graph. Lower one extra i1 PHI
//! for each reachable destination, including cycles. Ordinary consuming
//! instructions trap eagerly. A select checks only the chosen operand.
use crate::{
    Inst::{self, *},
    Val::{self, *},
};

pub(crate) fn lower(blocks: &mut [Vec<Inst>], mut regs: usize) -> Result<usize, String> {
    if !blocks
        .iter()
        .flatten()
        .any(|inst| matches!(inst, Phi(_,arms) if arms.iter().any(|(_,v)| *v==Poison)))
    {
        return Ok(regs);
    }
    let mut queue = vec![];
    let mut links = vec![Vec::new(); regs];
    for i in blocks.iter().flatten() {
        if let Phi(d, arms) = i {
            for (_, v) in arms {
                match v {
                    Poison => queue.push(*d),
                    Reg(r) => links[*r].push(*d),
                    _ => (),
                }
            }
        }
    }

    let mut flags = vec![Imm(0); regs];
    while let Some(d) = queue.pop() {
        if flags[d] == Imm(0) {
            flags[d] = Reg(regs);
            regs += 1;
            queue.extend_from_slice(&links[d]);
        }
    }
    let flag = |v: Val| match v {
        Poison => Imm(1),
        Reg(i) => flags[i],
        Imm(_) => Imm(0),
    };
    for body in blocks {
        let old = std::mem::take(body);
        for mut inst in old {
            let mut guard = |v| {
                if let Reg(id) = flag(v) {
                    body.push(Guard(Reg(id)))
                }
            };
            match &mut inst {
                Phi(d, arms) => {
                    if let Reg(shadow) = flags[*d] {
                        let mut incoming = Vec::with_capacity(arms.len());
                        for (b, v) in arms {
                            incoming.push((*b, flag(*v)));
                            if *v == Poison {
                                *v = Imm(0)
                            }
                        }
                        body.push(Phi(shadow, incoming));
                    }
                }
                Select(_, c, a, b) => {
                    guard(*c);
                    let (left, right) = (flag(*a), flag(*b));
                    if (left, right) != (Imm(0), Imm(0)) {
                        body.push(Select(regs, *c, left, right));
                        body.push(Guard(Reg(regs)));
                        regs += 1;
                    }
                }
                Fma(_, _, a, b, c) | Fill(a, b, c) | Copy(a, b, c, _) => {
                    guard(*a);
                    guard(*b);
                    guard(*c)
                }
                Calloc(_, a, b)
                | Realloc(_, a, b)
                | Bin(_, _, _, a, b)
                | Cmp(_, _, _, a, b)
                | Gep(_, a, _, _, b)
                | Store(_, a, b) => {
                    guard(*a);
                    guard(*b)
                }
                Malloc(_, a)
                | Free(a)
                | Load(_, _, a)
                | Unary(_, _, _, a)
                | Cast(_, _, _, a, _)
                | Cond(a, _, _)
                | Ret(Some(a)) => guard(*a),
                Call(_, _, args) => {
                    for a in args {
                        guard(*a)
                    }
                }
                // A frozen poisoned PHI uses its zero payload as a stable value.
                Freeze(..) | Nop | Alloca(..) | Unreachable | Br(_) | Ret(None) | Guard(_) => (),
            }
            body.push(inst);
        }
    }
    if regs > 16384 {
        return Err("too many registers after poison lowering".into());
    }
    Ok(regs)
}
