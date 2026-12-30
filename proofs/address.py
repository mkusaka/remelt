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
# Keep the decision expressions from global_record. The abstract inputs
# stand for token reads and decoded bytes, including a failed count parse.
record = Path("src/record_abi.rs").read_text()
[materialize] = re.findall(r"fn global_record\(.*?\) -> Parsed<Vec<u8>> \{(.*?)\n\}", record, re.S)
[fixed] = re.findall(
    r"if let Member::Fixed\(bytes, count, ty\) = field \{(.*?)\n        \}",
    materialize, re.S,
)
for statement in [
    "let mut header = *c;", 'header.expect("[")?;', 'header.expect("x")?;',
    'header.expect("]")?;', "let field_data = constant_array(c, size, env)?;",
]:
    if fixed.count(statement) != 1:
        raise SystemExit(f"Review fixed member decoding: {statement}")
    fixed = fixed.replace(statement, "")
fixed = fixed.replace("header.next()?.parse::<usize>()", "parsed_count")
fixed = fixed.replace("header.ty()?", "parsed_type")
fixed = fixed.replace("*count", "count").replace("*bytes", "bytes").replace("*ty", "ty")
fixed = fixed.replace("gep_array_span", "array_span").replace(".into()", "")
fixed, replaced = re.subn(r"data\.extend\(field_data\);\s*continue;\s*$", "Ok(field_data)", fixed)
if replaced != 1:
    raise SystemExit("Review fixed member append")
fixed = "\n".join(line[8:] for line in fixed.splitlines() if line.strip())


def rejection(message):
    [test] = re.findall(
        r'if ([^\n]+) \{\s*return Err\("' + re.escape(message) + r'"\.into\(\)\);\s*\}',
        materialize,
    )
    return test.replace("record.size", "size").replace("*offset", "offset")


budget_check = rejection("global byte budget exceeded")
offset_check = rejection("global record field offset mismatch").replace("data.len()", "prior")
extent_check = rejection("empty or oversized global record").replace(
    "data.is_empty()", "(used == 0)").replace("data.len()", "used")
for statement in ("data.resize(*offset, 0);", "data.resize(record.size, 0);"):
    if materialize.count(statement) != 1:
        raise SystemExit(f"Review record padding: {statement}")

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

// Type IDs preserve equality only. A successful branch passes the same
// bytes to Vec::extend, with a length equal to the checked field span.
fn fixed_payload(count: usize, bytes: usize, ty: u64,
                 parsed_count: Result<usize,u8>, parsed_type: u64,
                 field_data: &[u8]) -> (r: Trap<&[u8]>)
    ensures
        r is Ok <==> (parsed_count == Ok(count) && parsed_type == ty
            && count * bytes <= 16777216 && field_data.len() == count * bytes),
        r is Ok ==> r->Ok_0@ == field_data@ && r->Ok_0.len() == count * bytes,
{
FIXED
}

// Keep the offset and final size checks independent. A bad offset must
// fail before allocation or append, even when a later check would fail.
fn record_bounds(size: usize, budget: usize, prior: usize,
                 offset: usize, used: usize) -> (ok: (bool, bool))
    ensures
        ok.0 <==> size <= budget && prior <= offset <= size,
        ok.1 <==> 0 < used <= size,
        ok.0 && ok.1 && offset <= used ==> offset - prior + (size - used) <= budget,
{
    let begin = !(BUDGET_CHECK) && !(OFFSET_CHECK);
    let finish = !(EXTENT_CHECK);
    (begin, finish)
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
""".replace("SPAN", span_body.strip()).replace("PACK", pack.strip()).replace("BODY", body)
    .replace("FIXED", fixed).replace("BUDGET_CHECK", budget_check)
    .replace("OFFSET_CHECK", offset_check).replace("EXTENT_CHECK", extent_check))
