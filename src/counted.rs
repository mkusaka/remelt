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
fn invariant(inst: &Inst, limit: Val) -> bool {
    use Inst::*;
    let dst = match inst {
        Nop => return true,
        Phi(d, _) | Select(d, ..) => d,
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
                && body[..body.len() - 1].iter().all(|i| invariant(i, limit))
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
