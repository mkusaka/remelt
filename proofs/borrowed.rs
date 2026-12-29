#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

// The only allocation in a fresh global-free view is ID 1. All its
// bytes were supplied by the caller. Compare the checked tail/slice
// test to the guest machine's checked end and allocation bound.
proof fn load_bounds(id:int, off:int, count:int, len:int, max:int, j:int)
    requires 0 <= off, 1 <= count <= 8, 0 <= len <= max,
    ensures
        (id == 1 && off <= len && count <= len-off)
            == (id == 1 && off+count <= max && off+count <= len),
        id == 1 && off <= len && count <= len-off ==>
            (0 <= j < count ==> 0 <= off+j < len),
{}

// The copied representation has Some(original[i]) in every slot.
// Compare each load lane and the full successful commit. Guest writes,
// allocations and callbacks are excluded from the selected entry.
proof fn initialized_view(bytes:Seq<u8>, memory:Seq<Option<u8>>, off:int, count:int)
    requires
        bytes.len() == memory.len(),
        forall |i:int| 0 <= i < bytes.len() ==> #[trigger] memory[i] == Some(bytes[i]),
        0 <= off, 1 <= count <= 8, off+count <= bytes.len(),
    ensures
        forall |j:int| 0 <= j < count ==> #[trigger] memory[off+j] == Some(bytes[off+j]),
        memory.map(|i:int,b:Option<u8>| b.unwrap()) == bytes,
{
    let output = memory.map(|i:int,b:Option<u8>| b.unwrap());
    assert(output =~= bytes);
}

// For any successful path through an immutable entry, accounting both
// transfer charges at their original sites agrees with a complete budget.
// A body trap is delivered after the input check and before copy-back.
proof fn budget(fuel:int, len:int, spent:int)
    requires 0 <= fuel <= u64::MAX, 0 <= len <= 16777216, spent >= 0,
    ensures
        (fuel >= len && fuel-len >= spent && fuel-len-spent >= len)
            == (fuel >= 2*len+spent),
        fuel >= len ==> 0 <= fuel-len <= u64::MAX,
        fuel >= len+spent ==> 0 <= fuel-len-spent <= u64::MAX,
        fuel >= 2*len+spent ==> 0 <= fuel-len-spent-len <= u64::MAX,
        len+spent <= fuel < 2*len+spent ==> fuel-len-spent < len,
{}
}
fn main() {}
