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
// A checked tail split into whole chunks covers the same bytes as every
// guest GEP and load. The increasing 64-bit counter exits on the last chunk.
proof fn stream_range(off:int, len:int, width:int, start:int, end:int, k:int, lane:int)
    requires
        0 <= off <= len <= 16777216,
        width == 1 || width == 2 || width == 4 || width == 8,
        0 <= start < end <= (len-off)/width,
        0 <= k < end-start, 0 <= lane < width,
    ensures
        end-start <= 16777216,
        0 <= start+k < i64::MAX,
        (start+k+1 == end) == (k == end-start-1),
        0 <= off+(start+k)*width <= i32::MAX,
        off+(start+k)*width+width <= len,
        0 <= off+start*width+k*width+lane < len,
        off+start*width+k*width+lane == off+(start+k)*width+lane,
        4294967296+off+(start+k)*width < 8589934592,
{
    if width == 1 {} else if width == 2 {} else if width == 4 {} else { assert(width == 8); }
}

// The accepted fast path has enough fuel for every prefix, with exactly
// the same residual fuel as charging the first k iterations individually.
proof fn stream_charge(fuel:int, cost:int, n:int, k:int)
    requires 0 <= fuel <= u64::MAX, 1 <= cost <= 64,
        1 <= n <= 16777216, 0 <= k < n,
    ensures
        0 < n*cost <= u64::MAX,
        fuel >= n*cost ==> cost <= fuel-k*cost <= u64::MAX,
        fuel >= n*cost ==> fuel-k*cost-cost-(n-k-1)*cost == fuel-n*cost,
{
    assert(0 < n*cost <= 1073741824) by(nonlinear_arith)
        requires 1 <= cost <= 64, 1 <= n <= 16777216;
    assert(0 <= k*cost <= n*cost-cost) by(nonlinear_arith)
        requires 1 <= cost, 0 <= k < n;
    assert(k*cost+cost+(n-k-1)*cost == n*cost) by(nonlinear_arith);
}
// The initial load observes the base before any grouped GEP. If that
// byte exists, all small positive offsets fit a signed guest address.
// The maximal accessed byte witnesses failure of a short window.
proof fn read_window(off:int, len:int, offsets:Seq<int>, high:int, delta:int)
    requires 0 <= off <= u32::MAX, 0 <= len <= 16777216,
        0 <= high <= 64, offsets.contains(high),
        forall|i:int| 0 <= i < offsets.len() ==> 0 <= #[trigger] offsets[i] <= high,
        0 <= delta <= 64,
    ensures
        (off + high + 1 <= len) == (forall|i:int| 0 <= i < offsets.len()
            ==> 0 <= off + #[trigger] offsets[i] < len),
        off < len ==> 0 <= off + delta <= i32::MAX,
        off < len ==> 4294967296 <= 4294967296 + off + delta < 8589934592,
        off >= len ==> off + high + 1 > len,
{
    let j = choose|i:int| 0 <= i < offsets.len() && offsets[i] == high;
    assert(offsets[j] == high);
}
}
fn main() {}
