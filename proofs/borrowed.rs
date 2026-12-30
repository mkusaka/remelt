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

// Both checked slices select the same counter interval. Splitting off
// the last element before zip neither shortens a prefix nor skips a
// lane, even when the underlying byte ranges overlap or widths differ.
proof fn paired_streams(bytes:Seq<u8>, a:int, b:int, wa:int, wb:int,
    start:int, end:int, k:int, i:int, j:int, fuel:int, cost:int)
    requires
        0 <= a <= bytes.len(), 0 <= b <= bytes.len(), bytes.len() <= 16777216,
        wa == 1 || wa == 2 || wa == 4 || wa == 8,
        wb == 1 || wb == 2 || wb == 4 || wb == 8,
        0 <= start < end <= (bytes.len()-a)/wa, end <= (bytes.len()-b)/wb,
        0 <= k < end-start, 0 <= i < wa, 0 <= j < wb,
        0 <= fuel <= u64::MAX, 1 <= cost <= 64,
    ensures
        (start+k+1 == end) == (k == end-start-1),
        0 <= a+start*wa+k*wa+i < bytes.len(),
        0 <= b+start*wb+k*wb+j < bytes.len(),
        (bytes[a+start*wa+k*wa+i], bytes[b+start*wb+k*wb+j])
            == (bytes[a+(start+k)*wa+i], bytes[b+(start+k)*wb+j]),
        fuel >= (end-start)*cost ==> cost <= fuel-k*cost,
        fuel >= (end-start)*cost ==>
            fuel-k*cost-cost-(end-start-k-1)*cost == fuel-(end-start)*cost,
{
    stream_range(a,bytes.len() as int,wa,start,end,k,i);
    stream_range(b,bytes.len() as int,wb,start,end,k,j);
    stream_charge(fuel,cost,end-start,k);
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

// A zipped, affordable prefix stops strictly before the last iteration.
// The guard uses the available whole chunks, not the requested count,
// which can exceed the allocation or be too large to multiply by cost.
proof fn scan_iteration(off:int, len:int, n:int, prefix:int, k:int, head:int, latch:int, fuel:int)
    requires 0 <= off, off+prefix <= len <= 16777216,
        0 < prefix < n <= u64::MAX, 0 <= k < prefix,
        1 <= head <= 65, 1 <= latch <= 64,
        prefix*(head+latch) <= fuel <= u64::MAX,
    ensures
        0 <= off+k < len,
        off+k+1 <= len && off+k+1 <= i32::MAX,
        4294967296+off+k+1 < 8589934592,
        1 <= n-k-1 <= u64::MAX,
        0 < k*(head+latch)+head <= (k+1)*(head+latch) <= prefix*(head+latch),
        prefix*(head+latch) <= 2164260864,
        0 <= fuel-(k+1)*(head+latch) == fuel-k*(head+latch)-head-latch,
{
    let cost = head + latch;
    assert(0 <= k*cost && (k+1)*cost <= prefix*cost <= 2164260864) by(nonlinear_arith)
        requires 0 <= k < prefix <= 16777216, 1 <= cost <= 129;
    assert((k+1)*cost == k*cost+cost) by(nonlinear_arith);
}

// Each boolean is a total, independent lane predicate. An unsuccessful
// speculative chunk commits no state, leaving that chunk to scalar code.
spec fn scalar_scan(go: Seq<bool>, off:int, n:int, fuel:int, cost:int) -> (int,int,int)
    decreases go.len()
{
    if go.len() == 0 || !go[0] || n <= 1 || fuel < cost { (off,n,fuel) }
    else { scalar_scan(go.drop_first(),off+1,n-1,fuel-cost,cost) }
}

proof fn scan_prefix(go: Seq<bool>, off:int, n:int, fuel:int, cost:int)
    requires go.len() < n, 0 < cost, go.len()*cost <= fuel,
        forall|i:int| 0 <= i < go.len() ==> #[trigger] go[i],
    ensures scalar_scan(go,off,n,fuel,cost) ==
        (off+go.len(),n-go.len(),fuel-go.len()*cost),
    decreases go.len()
{
    if go.len() > 0 {
        let tail = go.drop_first();
        assert(go[0]);
        assert forall|i:int| 0 <= i < tail.len() implies #[trigger] tail[i] by {
            assert(go[i+1]);
        }
        assert(go.len()*cost == tail.len()*cost+cost) by(nonlinear_arith)
            requires go.len() == tail.len()+1;
        assert(tail.len()*cost >= 0) by(nonlinear_arith) requires cost > 0;
        scan_prefix(tail,off+1,n-1,fuel-cost,cost);
    }
}
}
fn main() {}
