"""Verify source-index resolution and the allocation interval for leaf frames."""
from pathlib import Path

source = Path("src/leaf_index.rs").read_text()
signature = "fn leaf_index(id: u32, next_id: u32, depth: usize) -> Trap<usize> {"
if source.count(signature) != 1 or not source.startswith("#[inline]\n" + signature):
    raise SystemExit("Review leaf index contract")
print(r"""
#![forbid(unsafe_code)]
use vstd::prelude::*;
verus! {
type Trap<T> = Result<T, &'static str>;
""" + source.removeprefix("#[inline]\n").replace(signature, """
fn leaf_index(id: u32, next_id: u32, depth: usize) -> (r: Trap<usize>)
    requires depth <= 8, depth <= next_id, next_id < 0x80000000,
    ensures
        r is Ok <==> next_id - depth < id <= next_id,
        r is Ok ==> r->Ok_0 < depth,
        r is Ok ==> id == next_id - depth + 1 + r->Ok_0,
{
""") + r"""
// Stack addresses are dense until the whole leaf returns. Entry may
// follow a buffer transfer or earlier invocations on a persistent machine.
proof fn fresh(next: int, depth: int, id: int)
    requires 0 <= depth < 8, depth <= next < 0x7fffffff,
    ensures
        0 <= depth + 1 <= 8,
        depth + 1 <= next + 1 < 0x80000000,
        next + 1 - (depth + 1) == next - depth,
        next - depth < id <= next ==> id != next + 1,
        next + 1 - (next - depth + 1) == depth,
{}

proof fn restored(next: int, issued: int, depth: int, old: int)
    requires 0 < old <= next, 0 <= depth <= 8, issued == next + depth,
    ensures !(issued - depth < old <= issued),
            !(next - 0 < old <= next),
{}

proof fn buffer_disjoint(next: int, depth: int)
    requires 0 <= depth <= 8, 1 + depth <= next,
    ensures !(next - depth < 1 <= next),
{}

proof fn admission(live: int, n: int)
    requires 0 <= live <= 16777216, 0 <= n <= 8,
    ensures (n <= 16777216 - live <==> live + n <= 16777216),
            n <= 16777216 - live ==> 0 <= live + n <= 16777216,
{}
}
fn main() {}
""")
