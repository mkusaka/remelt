"""Verify guest variadic slot bounds, separation and cursor arithmetic."""
from pathlib import Path
import re

source = Path("src/variadic.rs").read_text()
[body] = re.findall(r"^fn slot\(i: usize\) -> usize (\{.*?^\})", source, re.M | re.S)
for anchor in [
    "args.len() + anonymous.len() >= 256",
    "old.max(slot((args.len() + anonymous.len()).max(6)))",
    "slot(args.len() + i)",
    "self.va_field(frame, slot(n.max(6)))",
    "Val::Imm((n.min(6) * 8) as u64)",
    'Inst::Cmp(r, "ult".into(), 32, gp, Val::Imm(48))',
    "Inst::Select(r, fits, reg, stack)",
    'Inst::Bin(r, "add".into(), 32, gp, Val::Imm(8))',
    "Inst::Select(r, fits, next_gp, gp)",
    "self.va_field(stack, 8)",
    "Inst::Select(r, fits, stack, next_stack)",
]:
    if source.count(anchor) != 1:
        raise SystemExit(f"Review variadic lowering: {anchor}")

print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;
verus! {
spec fn offset(i: int) -> int {
    if i < 6 { 8 * i } else { 8 * i + 128 }
}
spec fn gp(i: int) -> int { if i < 6 { 8*i } else { 48 } }
spec fn stack(i: int) -> int { if i < 6 { 176 } else { 8*i + 128 } }

fn slot(i: usize) -> (r: usize)
    requires i <= 256,
    ensures r == offset(i as int), r <= 2176, r % 8 == 0,
""" + body + """

proof fn frame(i:int, n:int)
    requires 0 <= i < n <= 256,
    ensures offset(i) + 8 <= offset(if n < 6 { 6 } else { n }),
            offset(i) + 8 <= 48 || 176 <= offset(i),
            offset(i) + 8 <= offset(n),
{}

proof fn cursor(i:int)
    requires 0 <= i < 256,
    ensures
        gp(i) == 8 * (if i < 6 { i } else { 6 }),
        stack(i) == offset(if i < 6 { 6 } else { i }),
        offset(i) == if gp(i) < 48 { gp(i) } else { stack(i) },
        gp(i+1) == if gp(i) < 48 { gp(i)+8 } else { gp(i) },
        stack(i+1) == if gp(i) < 48 { stack(i) } else { stack(i)+8 },
{}
}
fn main() {}
""")
