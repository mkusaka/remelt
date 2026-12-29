"""Generate a Verus obligation from the address expression used by the runtime."""

import re
from pathlib import Path

source = Path("src/runtime.rs").read_text(encoding="utf-8")
matches = re.findall(
    r"fn pack\(ptr: u64, offset: u32\) -> u64 \{\s*([^{};]+)\s*\}",
    source,
)
if len(matches) != 1:
    raise SystemExit("Expected one pack expression. Review its verification contract.")

print(
    """
use vstd::prelude::*;

verus! {
proof fn unsigned_mask_bound(value: u64, mask: u64, k: u64) {
    assert((value & mask) <= mask) by (bit_vector);
    assert(mask < k ==> (value & mask) < k) by (bit_vector);
}

proof fn unsigned_order(value: u64, bound: u64, k: u64)
    requires value <= bound, bound < k,
{
    assert(value < k && value <= k && value != k);
    assert(!(value >= k) && !(value > k) && !(value == k));
}

proof fn pack_preserves_both_fields(ptr: u64, offset: u32) {
    assert(((EXPRESSION) >> 32) == (ptr >> 32)) by (bit_vector);
    assert(((EXPRESSION) as u32) == offset) by (bit_vector);
}
}

fn main() {}
""".replace("EXPRESSION", matches[0].strip())
)
