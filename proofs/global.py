"""Verify the runtime's read-only guest byte ranges in Verus."""
from pathlib import Path
import re

runtime = Path("src/runtime.rs").read_text(encoding="utf-8")
constant = "const GLOBAL_BASE: u32 = 0x8000_0000;"
signature = "    fn global_slice(globals: &[Box<[u8]>], ptr: u64, n: usize) -> Trap<&[u8]> {"
if runtime.count(signature) != 1 or runtime.splitlines().count(constant) != 1:
    raise SystemExit("Review global_slice and GLOBAL_BASE")
body, end, _ = runtime.split(signature, 1)[1].partition("\n    }")
if not end:
    raise SystemExit("Review global_slice body")
# Only annotate the closure. Retain its original expression, which Verus
# independently checks against this contract before using it in and_then.
closure = re.compile(r"\.and_then\(\|tail\| ([^\n]+)\)$", re.MULTILINE)
body, count = closure.subn(
    r""".and_then(|tail: &[u8]| -> (result: Option<&[u8]>)
                ensures
                    result is Some <==> n <= tail.len(),
                    result is Some ==> result->Some_0@ == tail@.subrange(0, n as int),
                { \1 })""",
    body,
)
if count != 1:
    raise SystemExit("Review the global_slice closure")
print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {
type Trap<T> = Result<T, &'static str>;
""" + constant + """
spec fn slot(ptr: u64) -> int {
    ((ptr >> 32) as u32) as int - GLOBAL_BASE
}
spec fn offset_of(ptr: u64) -> int {
    (ptr as u32) as int
}
fn global_slice(globals: &[Box<[u8]>], ptr: u64, n: usize) -> (r: Trap<&[u8]>)
    ensures
        r is Ok <==> (0 <= slot(ptr) < globals.len()
          && offset_of(ptr) + n <= globals@[slot(ptr)].len()),
        r is Ok ==> r->Ok_0.len() == n,
        r is Ok ==> r->Ok_0@ == globals@[slot(ptr)]@.subrange(offset_of(ptr),offset_of(ptr)+n),
    {
""" + body + """
    }
}
fn main() {}
""")
