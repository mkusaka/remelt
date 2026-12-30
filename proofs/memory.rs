#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

// Guest identity is independent of the dense host index. Model stack entries
// in push order and heap entries by membership (including writable globals).
spec fn ordered(s: Seq<nat>, next: nat) -> bool {
    &&& forall|i:int| 0 <= i < s.len() ==> 0 < #[trigger] s[i] <= next
    &&& forall|i:int,j:int| 0 <= i < j < s.len() ==> s[i] < s[j]
}

spec fn valid(s: Seq<nat>, h: Set<nat>, next: nat) -> bool {
    &&& next < 0x8000_0000
    &&& ordered(s, next)
    &&& forall|id:nat| #[trigger] h.contains(id) ==>
        (0 < id <= next || 0xc000_0000 <= id <= 0xffff_ffff)
    &&& forall|i:int| 0 <= i < s.len() ==> !h.contains(#[trigger] s[i])
}

spec fn live(s: Seq<nat>, h: Set<nat>, id: nat) -> bool {
    s.contains(id) || h.contains(id)
}

proof fn fresh(s: Seq<nat>, h: Set<nat>, next: nat, global_slot:nat)
    requires valid(s,h,next), next < 0x8000_0000 - 1, global_slot < 65536,
    ensures
        !live(s,h,next+1),
        0 < next+1 < 0x8000_0000,
        !live(s,h,0x8000_0000 + global_slot),
        next+1 < 0x8000_0000 + global_slot < 0xc000_0000,
        valid(s.push(next+1), h, next+1),
        valid(s, h.insert(next+1), next+1),
{
    let t = s.push(next+1);
    assert forall |i:int,j:int| 0 <= i < j < t.len() implies t[i] < t[j] by {
        if j == s.len() { assert(t[j] == next+1); }
        else { assert(t[j] == s[j]); }
        assert(t[i] == s[i]);
    }
    assert forall |i:int| 0 <= i < t.len() implies
        0 < #[trigger] t[i] <= next+1 && !h.contains(t[i]) by {
        if i == s.len() { assert(t[i] == next+1); }
        else { assert(t[i] == s[i]); }
    }
}

// A suffix is retired without rewinding next_id. A heap entry can move to
// another dense slot, but restore never changes the heap's set of IDs.
proof fn restore(s:Seq<nat>, h:Set<nat>, next:nat, mark:int, retired:int)
    requires valid(s,h,next), 0 <= mark <= retired < s.len(),
    ensures
        valid(s.take(mark), h, next),
        !live(s.take(mark), h, s[retired]),
        s[retired] <= next,
        forall|i:int| 0 <= i < mark ==> #[trigger] s.take(mark)[i] == s[i],
{
    let t = s.take(mark);
    assert forall |i:int| 0 <= i < mark implies t[i] < s[retired] by {
        assert(t[i] == s[i]);
    }
}

// Induct over arbitrary future dynamic allocations and deletions. A free
// or restore may drop any subset. Resize is deletion plus fresh insertion.
enum Change { Drop(Set<nat>), New }

spec fn stays_dead(ops:Seq<Change>, ids:Set<nat>, next:nat, stale:nat) -> bool
    decreases ops.len()
{
    !ids.contains(stale) && (ops.len() == 0 || match ops[0] {
        Change::Drop(removed) => stays_dead(ops.drop_first(), ids.difference(removed), next, stale),
        Change::New => next >= 0x8000_0000 - 1 ||
            stays_dead(ops.drop_first(), ids.insert(next+1), next+1, stale),
    })
}

proof fn no_reuse(ops:Seq<Change>, ids:Set<nat>, next:nat, stale:nat)
    requires stale <= next, !ids.contains(stale),
    ensures stays_dead(ops,ids,next,stale),
    decreases ops.len()
{
    if ops.len() > 0 {
        match ops[0] {
            Change::Drop(removed) =>
                no_reuse(ops.drop_first(),ids.difference(removed),next,stale),
            Change::New => {
                if next < 0x8000_0000 - 1 {
                    no_reuse(ops.drop_first(),ids.insert(next+1),next+1,stale);
                }
            },
        }
    }
}

// swap_remove(index) replaces index with the last element, then shortens
// storage. Check the single-index repair for every surviving allocation.
proof fn repair(slots:Seq<nat>, removed:int, other:int)
    requires 0 <= removed < slots.len(), 0 <= other < slots.len(), removed != other,
             slots.no_duplicates(),
{
    let last = slots.len()-1;
    let after = slots.update(removed,slots[last]).take(last);
    let repaired = if other == last { removed } else { other };
    assert(0 <= repaired < after.len());
    assert(after[repaired] == slots[other]);
    assert(after[repaired] != slots[removed]);
}

// live excludes freed objects. For resize old is replaced, not added twice.
proof fn budget(live_bytes:nat, objects:nat, old:nat, size:nat, fuel:nat)
    requires live_bytes <= 16*1024*1024, old <= live_bytes,
             objects < 65536, size <= fuel,
             size <= 16*1024*1024 - (live_bytes-old),
    ensures
        0 <= live_bytes-old+size <= 16*1024*1024,
        (live_bytes-old+size)-size == live_bytes-old,
        old == 0 ==> live_bytes+size <= 16*1024*1024,
        objects + 1 <= 65536,
        0 <= fuel-size && (fuel-size)+size == fuel,
{}

type Bytes = Seq<Option<u8>>;

spec fn fits(a:Bytes, start:int, n:int) -> bool {
    0 <= start && 0 <= n && start+n <= a.len()
}

spec fn initialized(a:Bytes, start:int, n:int) -> bool {
    forall|i:int| start <= i < start+n ==> #[trigger] a[i] is Some
}

spec fn load(a:Bytes, start:int, n:int) -> Option<Seq<u8>> {
    if fits(a,start,n) && initialized(a,start,n) {
        Some(Seq::new(n as nat, |i:int| a[start+i]->Some_0))
    } else { None }
}

// Byte payload is the already-masked little-endian prefix from Machine::store.
spec fn write(a:Bytes, start:int, payload:Bytes) -> Bytes {
    Seq::new(a.len(), |i:int|
        if start <= i < start+payload.len() { payload[i-start] } else { a[i] })
}

proof fn store_load(a:Bytes, start:int, data:Seq<u8>, width:int)
    requires 1 <= width <= 64, data.len() == (width+7)/8, fits(a,start,data.len() as int),
{
    let n = data.len() as int;
    let payload = Seq::new(data.len(), |i:int| Some(data[i]));
    let b = write(a,start,payload);
    assert(1 <= n <= 8);
    assert(b.len() == a.len());
    assert forall|i:int| start <= i < start+n implies b[i] is Some by {
        assert(payload[i-start] == Some(data[i-start]));
    }
    assert(initialized(b,start,n));
    assert(load(b,start,n)->Some_0 =~= data);
    assert(load(b,start,n) == Some(data));
    assert forall|i:int| 0 <= i < a.len() && !(start <= i < start+n)
        implies b[i] == a[i] by {}
}

proof fn load_rejects(a:Bytes, start:int, n:int, i:int)
    requires !fits(a,start,n) || (start <= i < start+n && a[i] is None),
    ensures load(a,start,n) == None,
{}

proof fn copy_snapshot(src:Bytes, dst:Bytes, s:int, d:int, n:int)
    requires fits(src,s,n), fits(dst,d,n),
{
    let result = write(dst,d,src.subrange(s,s+n));
    assert(result.len() == dst.len());
    assert forall|i:int| 0 <= i < n implies
        0 <= d+i < result.len() && 0 <= s+i < src.len() && #[trigger] result[d+i] == src[s+i] by {}
    assert forall|i:int| 0 <= i < dst.len() && !(d <= i < d+n)
        implies result[i] == dst[i] by {}
    if initialized(src,s,n) {
        assert forall|i:int| d <= i < d+n implies result[i] is Some by {
            assert(src[s+(i-d)] is Some);
        }
    } else {
        let i = choose|i:int| s <= i < s+n && !(src[i] is Some);
        assert(!(result[d+(i-s)] is Some));
        assert(!initialized(result,d,n));
    }
    assert(initialized(src,s,n) == initialized(result,d,n));
    if src == dst && s == d { assert(result =~= src); }
    if n == 0 { assert(result =~= dst); }
}

proof fn memcpy_guard(s:int, d:int, n:int)
    requires s>=0, d>=0, n>=0,
{
    let gap = if s < d { d-s } else { s-d };
    assert((d != s && gap < n) == (d != s && s < d+n && d < s+n));
}

// Executable counterpart of the transactional tail of with_buffer. The
// execute/access outcomes are abstract inputs. The scan must finish before
// the first write, even if a late element is uninitialized.
fn commit(host: &mut [u8], output: &[Option<u8>], completed: bool, fuel: u64) -> (ok: bool)
    ensures
        ok == (completed && old(host)@.len() <= fuel &&
            output@.len() == old(host)@.len() && initialized(output@,0,output@.len() as int)),
        !ok ==> final(host)@ == old(host)@,
        ok ==> final(host)@.len() == output@.len(),
        ok ==> forall|i:int| 0 <= i < output@.len() ==>
            #[trigger] output@[i] == Some(final(host)@[i]),
{
    if !completed || fuel < host.len() as u64 || output.len() != host.len() {
        return false;
    }
    let mut i = 0usize;
    while i < output.len()
        invariant
            i <= output.len(),
            host@ == old(host)@,
            output.len() == host.len(),
            forall|j:int| 0 <= j < i ==> output@[j] is Some,
        decreases output.len()-i,
    {
        if output[i].is_none() {
            return false;
        }
        i += 1;
    }
    i = 0;
    while i < output.len()
        invariant
            i <= output.len(),
            output.len() == host.len(),
            initialized(output@,0,output@.len() as int),
            forall|j:int| 0 <= j < i ==> #[trigger] output@[j] == Some(host@[j]),
        decreases output.len()-i,
    {
        host[i] = output[i].unwrap();
        i += 1;
    }
    true
}

fn charge(fuel:u64, n:u64) -> (remaining:Option<u64>)
    ensures
        remaining is Some <==> n <= fuel,
        remaining is Some ==> remaining->Some_0 + n == fuel,
{
    fuel.checked_sub(n)
}

fn locate_end(offset:usize, n:usize, len:usize) -> (result:Option<usize>)
    ensures
        result is Some <==> offset+n <= len,
        result is Some ==> result->Some_0 == offset+n,
{
    match offset.checked_add(n) {
        Some(end) if end <= len => Some(end),
        _ => None,
    }
}

fn new_id(next_id:u32) -> (result:Option<u32>)
    ensures
        result is Some <==> next_id < 0x8000_0000 - 1,
        result is Some ==> result->Some_0 == next_id+1 && result->Some_0 < 0x8000_0000,
{
    if next_id >= 0x8000_0000 - 1 { None } else { Some(next_id+1) }
}

proof fn disjoint_ptrs(a:u32, b:u32, x:u32, y:u32)
    requires a != b,
{
    assert((((a as u64) << 32) | (x as u64)) != (((b as u64) << 32) | (y as u64)))
        by (bit_vector) requires a != b;
}

spec fn total(s: Seq<nat>) -> nat
    decreases s.len()
{
    if s.len()==0 { 0 } else { total(s.drop_last()) + s.last() }
}

spec fn restored_bytes(stack:Seq<nat>, mark:int, live:int) -> int
    decreases stack.len()
{
    if mark < stack.len() && stack.len()>0 {
        restored_bytes(stack.drop_last(),mark,live-stack.last())
    } else { live }
}

proof fn restore_accounting(stack:Seq<nat>, mark:int, persistent:nat, live:nat)
    requires
        0 <= mark <= stack.len(),
        live == total(stack) + persistent,
        live <= 16777216,
    ensures
        restored_bytes(stack,mark,live as int) == total(stack.take(mark)) + persistent,
        persistent <= restored_bytes(stack,mark,live as int) <= live,
    decreases stack.len()
{
    if mark < stack.len() {
        assert(stack.last() <= live);
        assert(stack.drop_last().take(mark) =~= stack.take(mark));
        restore_accounting(stack.drop_last(),mark,persistent,(live-stack.last()) as nat);
    } else {
        assert(stack.take(mark) =~= stack);
    }
}

// Indexed equivalents of the byte loops over the already checked access
// window. These cover all lengths 0..=8, including non-byte-aligned widths
// after conversion to a byte count. The caller supplies the masked bytes.
fn store_window(window: &mut [Option<u8>], data: &[u8;8])
    requires old(window)@.len() <= 8,
    ensures
        final(window)@.len() == old(window)@.len(),
        forall |i:int| 0 <= i < final(window)@.len() ==>
            #[trigger] final(window)@[i] == Some(data@[i]),
{
    let mut i = 0usize;
    while i < window.len()
        invariant
            i <= window.len() <= 8,
            window@.len() == old(window)@.len(),
            forall |j:int| 0 <= j < i ==> #[trigger] window@[j] == Some(data@[j]),
        decreases window.len()-i,
    {
        window[i] = Some(data[i]);
        i += 1;
    }
}

fn load_window(window: &[Option<u8>]) -> (out: Option<[u8;8]>)
    requires window.len() <= 8,
    ensures
        out is Some <==> initialized(window@,0,window@.len() as int),
        out is Some ==> forall |i:int| 0 <= i < window.len() ==>
            #[trigger] window@[i] == Some(out->Some_0@[i]),
        out is Some ==> forall |i:int| window.len() <= i < 8 ==>
            #[trigger] out->Some_0@[i] == 0,
{
    let mut bytes = [0u8;8];
    let mut i = 0usize;
    while i < window.len()
        invariant
            i <= window.len() <= 8,
            forall |j:int| 0 <= j < i ==> #[trigger] window@[j] == Some(bytes@[j]),
            forall |j:int| i <= j < 8 ==> bytes@[j] == 0,
        decreases window.len()-i,
    {
        match window[i] {
            Some(b) => bytes[i] = b,
            None => return None,
        }
        i += 1;
    }
    Some(bytes)
}

// Reconstructing a complete little-endian word from the low eight bits
// of each shifted lane recovers the normalized payload. The mask cannot
// reintroduce any high bits discarded on store.
proof fn little_endian_word(value:u64, mask:u64) {
    assert((
        ((value as u8) as u64)
        | ((((value >> 8) as u8) as u64) << 8)
        | ((((value >> 16) as u8) as u64) << 16)
        | ((((value >> 24) as u8) as u64) << 24)
        | ((((value >> 32) as u8) as u64) << 32)
        | ((((value >> 40) as u8) as u64) << 40)
        | ((((value >> 48) as u8) as u64) << 48)
        | ((((value >> 56) as u8) as u64) << 56)
    ) == value) by (bit_vector);
    assert(((value & mask) & mask) == (value & mask)) by (bit_vector);
}

// Heap resize preserves a prefix, retires the old dynamic ID, and
// initializes no new byte. The caller checks the budget before committing.
proof fn resize(s:Seq<nat>, h:Set<nat>, next:nat, old:nat, bytes:Bytes, n:nat)
    requires valid(s,h,next), h.contains(old), 0 < old <= next,
             next < 0x8000_0000 - 1, n > 0,
{
    fresh(s,h,next,0);
    let after = h.remove(old).insert(next+1);
    assert(valid(s,after,next+1));
    assert(!live(s,after,old));
    assert(after.contains(next+1));
    assert forall |i:nat| i != old && i != next+1 implies
        after.contains(i) == h.contains(i) by {}
    let resized:Bytes = Seq::new(n, |i:int| if i < bytes.len() { bytes[i] } else { None });
    assert forall |i:int| 0 <= i < n && i < bytes.len() implies resized[i] == bytes[i] by {}
    assert forall |i:int| bytes.len() <= i < n implies resized[i] is None by {}
}


// Checkpoints are accepted only at a live prefix within the current frame.
// Restoring that prefix leaves every caller allocation untouched.
proof fn protected_prefix(s:Seq<nat>, h:Set<nat>, next:nat,
                          floor:int, depth:int, retired:int)
    requires valid(s,h,next), 0 <= floor <= depth <= retired < s.len(),
    ensures
        valid(s.take(depth),h,next),
        s.take(depth).take(floor) == s.take(floor),
        !live(s.take(depth),h,s[retired]),
{
    restore(s,h,next,depth,retired);
    assert(s.take(depth).take(floor) =~= s.take(floor));
}

// A saved nonempty boundary cannot be resurrected by restoring to a shorter
// prefix and subsequently reusing the same depth with a fresh allocation.
proof fn stale_boundary(s:Seq<nat>, h:Set<nat>, next:nat, depth:int)
    requires valid(s,h,next), 1 <= depth <= s.len(), next < 0x7fff_ffff,
    ensures
        s.take(depth-1).push(next+1).len() == depth,
        s.take(depth-1).push(next+1)[depth-1] != s[depth-1],
        !live(s.take(depth-1).push(next+1),h,s[depth-1]),
{
    restore(s,h,next,depth-1,depth-1);
    let prefix = s.take(depth-1);
    fresh(prefix,h,next,0);
    assert(s[depth-1] <= next);
    assert(prefix.push(next+1)[depth-1] == next+1);
    assert(!prefix.push(next+1).contains(s[depth-1]));
}

// A product admitted by both guest budgets cannot wrap its byte count.
// Count zero still consumes an allocation ID and one object slot.
proof fn array_budget(stride:nat, count:nat, live_bytes:nat, objects:nat, fuel:nat)
    requires live_bytes + stride*count <= 16777216,
             objects < 65536, stride*count <= fuel,
    ensures
        stride*count <= 18446744073709551615,
        objects+1 <= 65536,
        (fuel - stride*count) + stride*count == fuel,
        count == 0 ==> live_bytes + stride*count == live_bytes,
{
    budget(live_bytes,objects,0,stride*count,fuel);
}

}
fn main() {}
