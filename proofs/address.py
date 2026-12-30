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
parser = Path("src/parser.rs").read_text()
[step] = re.findall(
    r"for dim in outer.iter_mut\(\).rev\(\) \{(.*?)\n                \}", parser, re.S
)
setup, separator, span = step.partition("stride = ")
if not separator or " ".join(setup.split()) != 'c.expect("]")?; let count = *dim; *dim = stride;':
    raise SystemExit("Review array stride order")
if span != "gep_array_span(count, stride)?;":
    raise SystemExit("Review array stride error propagation")
[span_body] = re.findall(r"fn gep_array_span\(count: usize, stride: usize\) -> Result<usize, &'static str> \{(.*?)\n\}", parser, re.S)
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

// Each inside-out parser step retains the old stride for one index and
// uses the checked product when stepping across the entire enclosing array.
fn array_span(count: usize, stride: usize) -> (r: Trap<usize>)
    ensures r is Ok <==> count * stride <= 16777216,
            r is Ok ==> r->Ok_0 == count * stride,
{
    SPAN
}

spec fn fits(offset: int) -> bool {
    i32::MIN <= offset <= i32::MAX
}

spec fn row_offset(ptr: u64, count: usize, stride: usize, row: i64) -> int {
    (ptr as i32) as int + (row as int) * (count * stride)
}

spec fn element_offset(ptr: u64, count: usize, stride: usize, row: i64, col: i64) -> int {
    row_offset(ptr, count, stride, row) + col * stride
}

// Compose two extracted runtime steps. Both intermediate offsets must
// fit even when a later index would cancel an earlier overflow.
fn project_pair(ptr: u64, count: usize, stride: usize, row: i64, col: i64) -> (r: Trap<u64>)
    ensures r is Ok <==> (count * stride <= 16777216
        && fits(row_offset(ptr, count, stride, row))
        && fits(element_offset(ptr, count, stride, row, col))),
        r is Ok ==> r->Ok_0 >> 32 == ptr >> 32,
        r is Ok ==> r->Ok_0 as i32 == element_offset(ptr, count, stride, row, col),
{
    let span = array_span(count, stride)?;
    let start = if row == 0 { ptr } else { calculate(ptr, span, row)? };
    calculate(start, stride, col)
}

// A flattened path is in evaluation order, after type and layout resolution.
spec fn displacement(path: Seq<(usize, i64)>, n: nat) -> int
    decreases n
{
    if n == 0 { 0 } else {
        displacement(path, (n-1) as nat) + path[n-1].0 * path[n-1].1
    }
}

spec fn valid_prefixes(ptr: u64, path: Seq<(usize, i64)>, n: nat) -> bool
    decreases n
{
    n == 0 || (valid_prefixes(ptr, path, (n-1) as nat)
        && fits((ptr as i32) as int + displacement(path, n)))
}

fn project_path(ptr: u64, path: &[(usize, i64)], n: usize) -> (r: Trap<u64>)
    requires n <= path.len(),
    ensures r is Ok <==> valid_prefixes(ptr, path@, n as nat),
        r is Ok ==> r->Ok_0 >> 32 == ptr >> 32,
        r is Ok ==> r->Ok_0 as i32 == (ptr as i32) as int + displacement(path@, n as nat),
    decreases n
{
    if n == 0 { return Ok(ptr); }
    let start = project_path(ptr, path, n-1)?;
    let (stride, index) = path[n-1];
    calculate(start, stride, index)
}

}
fn main() {}
""".replace("SPAN", span_body.strip()).replace("PACK", pack.strip()).replace("BODY", body))
