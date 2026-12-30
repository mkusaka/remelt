//! Propagate explicit poison through PHIs, selects and total scalar operations.
//! Side effects and operations with potentially trapping payloads require guards.
use crate::{
    Inst::{self, *},
    Val::{self, *},
};

pub(crate) fn lower(blocks: &mut [Vec<Inst>], mut regs: usize) -> Result<usize, String> {
    let mut queue = vec![];
    let mut links = vec![Vec::new(); regs];
    for inst in blocks.iter_mut().flatten() {
        // Strict floating operations propagate literal poison, regardless
        // of the other inputs. Do not pass a poison literal to a backend.
        let poisoned = match *inst {
            Unary(d, _, _, Poison)
            | Bin(d, _, _, Poison, _)
            | Bin(d, _, _, _, Poison)
            | Cmp(d, _, _, Poison, _)
            | Cmp(d, _, _, _, Poison)
            | Fma(d, _, Poison, _, _)
            | Fma(d, _, _, Poison, _)
            | Fma(d, _, _, _, Poison) => Some(d),
            _ => None,
        };
        if let Some(d) = poisoned {
            *inst = Select(d, Imm(1), Poison, Imm(0));
        }
        // An invalid constant count always poisons the result. Represent it
        // using the ordinary select lowering so no backend evaluates the
        // shift, even when the payload itself comes from a register.
        if let Bin(d, op, w, _, Imm(n)) = inst
            && matches!(op.as_str(), "shl" | "lshr" | "ashr")
            && *n >= u64::from(*w)
        {
            *inst = Select(*d, Imm(1), Poison, Imm(0));
        }
        let mut link = |dst: usize, value: Val| match value {
            Poison => queue.push(dst),
            Reg(r) => links[r].push(dst),
            _ => (),
        };
        match &*inst {
            Phi(d, arms) => {
                for &(_, v) in arms {
                    link(*d, v)
                }
            }
            Select(d, c, x, y) => {
                for v in [c, x, y] {
                    link(*d, *v)
                }
            }
            Bin(d, op, _, _, Reg(_)) if matches!(op.as_str(), "shl" | "lshr" | "ashr") => {
                queue.push(*d)
            }
            Bin(d, op, _, a, b)
                if matches!(
                    op.as_str(),
                    "shl"
                        | "ashr"
                        | "lshr"
                        | "add"
                        | "sub"
                        | "mul"
                        | "mulhi"
                        | "smulh"
                        | "umulh"
                        | "and"
                        | "or"
                        | "xor"
                        | "umin"
                        | "umax"
                        | "smin"
                        | "smax"
                        | "uadd.sat"
                        | "usub.sat"
                        | "fadd"
                        | "fsub"
                        | "fmul"
                        | "fdiv"
                        | "frem"
                ) =>
            {
                link(*d, *a);
                link(*d, *b);
            }
            Fma(d, _, a, b, c) => {
                for v in [a, b, c] {
                    link(*d, *v);
                }
            }
            Unary(d, op, _, a)
                if matches!(
                    op.as_str(),
                    "fneg"
                        | "sqrt"
                        | "floor"
                        | "ceil"
                        | "trunc"
                        | "round"
                        | "roundeven"
                        | "abs"
                        | "ctlz"
                        | "cttz"
                        | "ctpop"
                        | "bswap"
                        | "bitreverse"
                ) =>
            {
                link(*d, *a)
            }
            Cmp(d, op, _, a, b) if !op.starts_with('p') => {
                link(*d, *a);
                link(*d, *b);
            }
            Cast(d, op, _, a, _)
                if matches!(
                    op.as_str(),
                    "trunc"
                        | "zext"
                        | "sext"
                        | "bitcast"
                        | "ptrtoaddr"
                        | "ptrtoint"
                        | "inttoptr"
                        | "uitofp"
                        | "sitofp"
                        | "fptrunc"
                        | "fpext"
                ) =>
            {
                link(*d, *a)
            }
            _ => (),
        }
    }
    if queue.is_empty() {
        return Ok(regs);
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
                Select(d, c, a, b) => {
                    if let Reg(shadow) = flags[*d] {
                        let cond = flag(*c);
                        let selected = if cond == Imm(0) {
                            shadow
                        } else {
                            regs += 1;
                            regs - 1
                        };
                        body.push(Select(selected, *c, flag(*a), flag(*b)));
                        if cond != Imm(0) {
                            body.push(Bin(shadow, "or".into(), 1, cond, Reg(selected)));
                        }
                        for v in [a, b] {
                            if *v == Poison {
                                *v = Imm(0);
                            }
                        }
                    }
                }
                Bin(d, op, w, a, b)
                    if matches!(op.as_str(), "shl" | "lshr" | "ashr") && matches!(*b, Reg(_)) =>
                {
                    let Reg(shadow) = flags[*d] else {
                        return Err("missing shift validity flag".into());
                    };
                    let inherited = [flag(*a), flag(*b)];
                    let mut validity = Vec::new();
                    for incoming in inherited.into_iter().filter(|v| *v != Imm(0)) {
                        validity.push((regs, incoming));
                        regs += 1;
                    }
                    let mut invalid = validity.first().map_or(shadow, |v| v.0);
                    body.push(Cmp(invalid, "uge".into(), *w, *b, Imm(u64::from(*w))));
                    for (i, (_, incoming)) in validity.iter().enumerate() {
                        let next = validity.get(i + 1).map_or(shadow, |v| v.0);
                        body.push(Bin(next, "or".into(), 1, Reg(invalid), *incoming));
                        invalid = next;
                    }
                    body.push(Select(regs, Reg(shadow), Imm(0), *b));
                    *b = Reg(regs);
                    regs += 1;
                }
                Bin(d, _, _, a, b) | Cmp(d, _, _, a, b) if flags[*d] != Imm(0) => {
                    if let Reg(shadow) = flags[*d] {
                        body.push(Bin(shadow, "or".into(), 1, flag(*a), flag(*b)));
                    }
                }
                Cast(d, op, _, a, _) if op == "ptrtoaddr" && flags[*d] != Imm(0) => {
                    // A discarded poison address has no offset to validate.
                    // Preserve its flag and feed the checked cast a safe word.
                    if let Reg(shadow) = flags[*d] {
                        body.push(Select(shadow, Imm(1), flag(*a), Imm(0)));
                        body.push(Select(regs, Reg(shadow), Imm(0), *a));
                        *a = Reg(regs);
                        regs += 1;
                    }
                }
                Unary(d, _, _, a) | Cast(d, _, _, a, _) if flags[*d] != Imm(0) => {
                    if let Reg(shadow) = flags[*d] {
                        body.push(Select(shadow, Imm(1), flag(*a), Imm(0)));
                    }
                }
                Freeze(d, a) if flag(*a) != Imm(0) => {
                    inst = Select(*d, flag(*a), Imm(0), *a);
                }
                Fma(d, _, a, b, c) => {
                    if let Reg(shadow) = flags[*d] {
                        body.push(Bin(regs, "or".into(), 1, flag(*a), flag(*b)));
                        body.push(Bin(shadow, "or".into(), 1, Reg(regs), flag(*c)));
                        regs += 1;
                    }
                }
                Fill(a, b, c) | Copy(a, b, c, _) | FormatPath(_, _, a, b, c) => {
                    guard(*a);
                    guard(*b);
                    guard(*c)
                }
                Calloc(_, a, b)
                | Strtod(_, a, b)
                | NumberIo(_, _, a, b)
                | Realloc(_, a, b)
                | Bin(_, _, _, a, b)
                | Cmp(_, _, _, a, b)
                | Gep(_, a, _, _, b)
                | Store(_, a, b) => {
                    guard(*a);
                    guard(*b)
                }
                StackArray(_, _, a)
                | StackRestore(a)
                | Malloc(_, a)
                | NumberLiteral(_, a, _)
                | CatchValue(_, a)
                | ExceptionTag(a, _, _)
                | Raise(a)
                | RaiseTo(a, _, _)
                | Free(a)
                | Load(_, _, a)
                | Unary(_, _, _, a)
                | Cast(_, _, _, a, _)
                | Cond(a, _, _)
                | Guard(a)
                | Ret(Some(a)) => guard(*a),
                Indirect(_, ptr, _, args)
                | Invoke(_, crate::InvokeTarget::Callback(ptr, _), args, _, _) => {
                    guard(*ptr);
                    for arg in args {
                        guard(*arg)
                    }
                }
                Call(_, _, args) | Invoke(_, _, args, _, _) => {
                    for a in args {
                        guard(*a)
                    }
                }
                Freeze(..) | Nop | StackSave(..) | Alloca(..) | Unreachable | Br(_) | Ret(None)
                | Landing(..) => (),
            }
            body.push(inst);
        }
    }
    if regs > 16384 {
        return Err("too many registers after poison lowering".into());
    }
    Ok(regs)
}
