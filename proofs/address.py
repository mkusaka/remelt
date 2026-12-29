"""Check the full address calculation after signed index interpretation."""
from pathlib import Path
import re

source = Path("src/runtime.rs").read_text()
[body] = re.findall(r"pub\(crate\) fn gep\([^\n]+ -> Trap<u64> \{(.*?)\n\}", source, re.S)
[pack] = re.findall(r"\nfn pack\(ptr: u64, offset: u32\) -> u64 \{(.*?)\n\}", source, re.S)
if body.count("signed(index, width)") != 1:
    raise SystemExit("Review index interpretation")
body = body.replace("signed(index, width)", "index")
result = "Ok(pack(ptr, offset as u32))"
if body.count(result) != 1:
    raise SystemExit("Review signed offset packing")
body = body.replace(result, "assert((offset as u32) as i32 == offset) by(bit_vector);\n    " + result)
print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;
verus! {
type Trap<T> = Result<T, &'static str>;

fn pack(ptr: u64, offset: u32) -> (out: u64)
    ensures out >> 32 == ptr >> 32, out as u32 == offset, out as i32 == offset as i32,
{
    let v = PACK;
    assert(v >> 32 == ptr >> 32 && v as u32 == offset && v as i32 == offset as i32) by(bit_vector)
        requires v == PACK;
    v
}

spec fn address(ptr: u64, index: i64, stride: usize) -> int {
    (ptr as i32) as int + (index as int) * (stride as int)
}

fn calculate(ptr: u64, stride: usize, index: i64) -> (r: Trap<u64>)
    ensures r is Ok <==> i32::MIN <= address(ptr,index,stride) <= i32::MAX,
            r is Ok ==> r->Ok_0 >> 32 == ptr >> 32,
            r is Ok ==> r->Ok_0 as i32 == address(ptr,index,stride),
{
    assert(0 <= stride <= 18446744073709551615);
    assert(i128::MIN - i32::MIN <= index * stride <= i128::MAX - i32::MAX) by(nonlinear_arith)
        requires 0 <= stride <= 18446744073709551615,
                 -9223372036854775808 <= index <= 9223372036854775807;
    BODY
}
}
fn main() {}
""".replace("PACK", pack.strip()).replace("BODY", body))
