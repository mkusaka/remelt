// Split dispatch keeps the frame alive across blocks. A temporary may
// instead live in the Rust arm if every read follows its only definition
// in the same arm, with no continuation, PHI or unwind boundary.
use crate::{Function, Inst, InvokeTarget, Val};

#[derive(Clone, Copy)]
enum Lifetime {
    Unseen,
    Defined(usize),
    Shared,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Binding {
    Frame,
    Temporary,
    Loop,
}

pub(super) fn analyze(f: &Function) -> Vec<Binding> {
    use Inst::*;
    use Lifetime::*;

    let mut slots = vec![Unseen; f.regs];
    slots[..f.args.len()].fill(Shared);
    for (block, instructions) in f.blocks.iter().enumerate() {
        let plain = !instructions.iter().any(|i| {
            matches!(
                i,
                Phi(..)
                    | Call(..)
                    | Indirect(..)
                    | Invoke(..)
                    | Raise(..)
                    | RaiseTo(..)
                    | Landing(..)
            )
        });
        for inst in instructions {
            let dest = operands(inst, |v| {
                if let Val::Reg(i) = v
                    && let Some(slot) = slots.get_mut(i)
                    && !matches!(*slot, Defined(b) if b == block)
                {
                    *slot = Shared;
                }
            });
            if let Some(slot) = dest.and_then(|d| slots.get_mut(d)) {
                *slot = if plain
                    && matches!(*slot, Unseen)
                    && matches!(
                        inst,
                        Fma(..)
                            | Unary(..)
                            | Bin(..)
                            | Cmp(..)
                            | Cast(..)
                            | Select(..)
                            | Load(..)
                            | Gep(..)
                            | Freeze(..)
                    ) {
                    Defined(block)
                } else {
                    Shared
                };
            }
        }
    }
    slots
        .into_iter()
        .map(|slot| match slot {
            Defined(_) => Binding::Temporary,
            _ => Binding::Frame,
        })
        .collect()
}

// Visit reads before the destination. This also keeps hand-built modules
// with a read before definition or repeated writes on the frame path.
fn operands(inst: &Inst, mut read: impl FnMut(Val)) -> Option<usize> {
    use Inst::*;
    match *inst {
        Nop | Unreachable | Br(_) | Ret(None) => None,
        Guard(x)
        | Free(x)
        | StackRestore(x)
        | ExceptionTag(x, ..)
        | Raise(x)
        | RaiseTo(x, ..)
        | Cond(x, ..)
        | Ret(Some(x)) => {
            read(x);
            None
        }
        Store(_, x, y) => {
            read(x);
            read(y);
            None
        }
        Copy(x, y, z, _) | Fill(x, y, z) => {
            read(x);
            read(y);
            read(z);
            None
        }
        Alloca(d, _) | StackSave(d) => Some(d),
        Freeze(d, x)
        | Unary(d, _, _, x)
        | Cast(d, _, _, x, _)
        | Load(d, _, x)
        | Malloc(d, x)
        | CatchValue(d, x)
        | NumberLiteral(d, x, _)
        | StackArray(d, _, x) => {
            read(x);
            Some(d)
        }
        Bin(d, _, _, x, y)
        | Cmp(d, _, _, x, y)
        | Gep(d, x, _, _, y)
        | Calloc(d, x, y)
        | Realloc(d, x, y)
        | Strtod(d, x, y)
        | NumberIo(d, _, x, y) => {
            read(x);
            read(y);
            Some(d)
        }
        Select(d, x, y, z) | Fma(d, _, x, y, z) | FormatPath(d, _, x, y, z) => {
            read(x);
            read(y);
            read(z);
            Some(d)
        }
        Phi(d, ref edges) => {
            for &(_, v) in edges {
                read(v);
            }
            Some(d)
        }
        Landing(d, selector, ..) => {
            // Both destinations must be shared in this nonlocal block.
            read(Val::Reg(selector));
            Some(d)
        }
        Call(d, _, ref args) | Indirect(d, _, _, ref args) | Invoke(d, _, ref args, _, _) => {
            if let Indirect(_, target, ..) | Invoke(_, InvokeTarget::Callback(target, _), ..) = inst
            {
                read(*target);
            }
            args.iter().copied().for_each(read);
            d
        }
    }
}

// Validate every read and the destination of a straight-line update.
pub(super) fn in_frame(inst: &Inst, regs: usize) -> bool {
    let mut valid = true;
    let dest = operands(inst, |v| {
        if matches!(v, Val::Reg(i) if i >= regs) {
            valid = false;
        }
    });
    valid && dest.is_none_or(|d| d < regs)
}

pub(super) fn source(v: Val, locals: &[Binding]) -> String {
    if let Val::Reg(i) = v {
        match locals.get(i) {
            Some(Binding::Temporary) => return format!("_t{i}"),
            Some(Binding::Loop) => return format!("_l{i}"),
            _ => {}
        }
    }
    super::expr(v)
}

pub(super) fn destination(d: usize, locals: &[Binding]) -> String {
    match locals.get(d) {
        Some(Binding::Temporary) => format!("let _t{d}"),
        Some(Binding::Loop) => format!("_l{d}"),
        _ => format!("r[{d}]"),
    }
}

// A local two-block loop can enter through either member and leave
// through either branch. Snapshot all frame-backed destinations before
// dispatch so even a skipped definition retains its incoming value.
// No continuation, variable-index PHI commit or storage transition
// can escape this scope. Guest loads and stores stay in source order.
pub(super) fn loop_slots(
    head: &[Inst],
    tail: &[Inst],
    block: usize,
    locals: &mut [Binding],
) -> Vec<usize> {
    use Inst::*;
    if head.len() + tail.len() > 64 {
        return Vec::new();
    }
    let phis = head
        .iter()
        .take_while(|inst| matches!(inst, Phi(..)))
        .count();
    if phis == 0 || !super::tuple_shape(&head[..phis]) {
        return Vec::new();
    }
    let mut slots = Vec::new();
    for (id, insts, start) in [(block, head, phis), (block + 1, tail, 0)] {
        if !matches!(insts.last(), Some(Cond(_, a, b)) if *a != id && *b != id) {
            return Vec::new();
        }
        for (index, inst) in insts.iter().enumerate() {
            if index >= start
                && index + 1 != insts.len()
                && !matches!(
                    inst,
                    Bin(..)
                        | Cmp(..)
                        | Cast(..)
                        | Gep(..)
                        | Load(..)
                        | Store(..)
                        | Select(..)
                        | Unary(..)
                        | Nop
                )
            {
                return Vec::new();
            }
            if !in_frame(inst, locals.len()) {
                return Vec::new();
            }
            let dest = operands(inst, |_| {});
            if let Some(d) = dest
                && locals[d] == Binding::Frame
                && !slots.contains(&d)
            {
                slots.push(d);
                if slots.len() > 16 {
                    return Vec::new();
                }
            }
        }
    }
    for &d in &slots {
        locals[d] = Binding::Loop;
    }
    slots
}

// Called after loop_slots has moved every definition in the pair out
// of Frame. A remaining frame register is invariant across both blocks.
// Only a unique block-local GEP can carry its validated allocation ID.
pub(super) fn loop_loads(tail: &[Inst], locals: &[Binding]) -> Vec<(usize, usize)> {
    use Inst::*;
    let mut sites = Vec::new();
    for (pos, inst) in tail.iter().enumerate() {
        let Load(_, 8 | 16 | 32 | 64, Val::Reg(pointer)) = *inst else {
            continue;
        };
        if locals[pointer] != Binding::Temporary {
            continue;
        }
        if let Some(base) = tail[..pos].iter().find_map(|op| match *op {
            Gep(d, Val::Reg(base), ..) if d == pointer && locals[base] == Binding::Frame => {
                Some(base)
            }
            _ => None,
        }) {
            sites.push((pos, base));
        }
    }
    sites
}
