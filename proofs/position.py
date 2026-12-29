"""Verify pointer placement against the actual shift and assignment expressions."""
from pathlib import Path

source = Path("src/buffer_position.rs").read_text()
signature = "fn position_buffer(all: &mut [u64], position: usize) -> Result<(), &'static str> {"
if source.count(signature) != 1:
    raise SystemExit("Review the position adapter signature")
body = source.split(signature)[1]
loop = "    for index in 0..position {"
if body.count(loop) != 1:
    raise SystemExit("Review position iteration bounds")
prefix, iteration = body.split(loop)
step, suffix = iteration.split("\n    }")
print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;
verus! {
fn position_buffer(all: &mut [u64], position: usize) -> (r: Result<(), &'static str>)
    ensures
        final(all)@.len() == old(all)@.len(),
        r is Ok <==> position < old(all)@.len(),
        r is Err ==> final(all)@ == old(all)@,
        r is Ok ==> final(all)@[position as int] == old(all)@[0],
        r is Ok ==> forall|i:int| 0 <= i < position ==>
            #[trigger] final(all)@[i] == old(all)@[i+1],
        r is Ok ==> forall|i:int| position < i < old(all)@.len() ==>
            #[trigger] final(all)@[i] == old(all)@[i],
{
""" + prefix + """
    let mut index = 0usize;
    while index < position
        invariant
            index <= position < all@.len(),
            all@.len() == old(all)@.len(),
            pointer == old(all)@[0],
            forall|i:int| 0 <= i < index ==> #[trigger] all@[i] == old(all)@[i+1],
            forall|i:int| index <= i < all@.len() ==> #[trigger] all@[i] == old(all)@[i],
        decreases position - index,
    {
""" + step + """
        index += 1;
    }
""" + suffix + """
}
fn main() {}
""")
