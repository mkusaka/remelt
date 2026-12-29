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
