"""Verify the exact label packing expression and its guest address partition."""
from pathlib import Path
import re

source = Path("src/parser.rs").read_text()
[expression] = re.findall(
    r"^fn block_token\(function: usize, block: usize\) -> u64 \{\n    ([^{};\n]+)\n\}$",
    source, re.M,
)
if "const BLOCK_LIMIT: usize = 4096;" not in source or "bodies.len() >= 1024" not in source:
    raise SystemExit("Review the label packing bounds")

print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

spec fn decodes(x: u64, f: u64, b: u64) -> bool {
    &&& ((x >> 44) & 1023) == f
    &&& ((x >> 32) & 4095) == b
    &&& (x & 0xffffffff) == 0
}

fn block_token(function: usize, block: usize) -> (r: u64)
    requires function < 1024, block < 4096,
    ensures
        decodes(r, function as u64, block as u64),
        0xa0000000 <= (r >> 32) < 0xa0400000,
{
    let v = EXPRESSION;
    let f = function as u64;
    let b = block as u64;
    assert(((v >> 44) & 1023) == f &&
           ((v >> 32) & 4095) == b &&
           (v & 0xffffffff) == 0 &&
           0xa0000000 <= (v >> 32) < 0xa0400000) by(bit_vector)
        requires v == FORMULA, f < 1024, b < 4096;
    v
}

proof fn unique(x:u64, f:u64, b:u64, g:u64, c:u64)
    requires decodes(x,f,b), decodes(x,g,c),
    ensures f == g && b == c,
{}

proof fn partition(x:u64, id:u64)
    requires 0xa0000000 <= (x >> 32) < 0xa0400000,
             id < 0x80000400 || 0xb0000000 <= id < 0xb0000400 || id >= 0xc0000000,
    ensures (x >> 32) != id,
{}

}
fn main() {}
""".replace("EXPRESSION", expression).replace(
    "FORMULA", expression.replace("function as u64", "f").replace("block as u64", "b")
))
