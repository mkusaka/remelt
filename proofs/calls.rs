#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

spec fn slot(id: nat) -> nat { 0xb0000000 + id }
spec fn token(id: nat) -> nat { slot(id) * 0x100000000 }

spec fn data(id: nat) -> bool {
    ||| 0 < id < 0x80000000
    ||| 0x80000000 <= id < 0x80000000 + 1024
    ||| 0xc0000000 <= id < 0xc0000000 + 1024
}

proof fn packing(id: u64, offset: u64)
    requires id <= 0xffffffff, offset <= 0xffffffff,
    ensures
        (((id << 32) | offset) >> 32) == id,
        (((id << 32) | offset) & 0xffffffff) == offset,
{
    assert((((id << 32) | offset) >> 32) == id) by(bit_vector)
        requires id <= 0xffffffff, offset <= 0xffffffff;
    assert((((id << 32) | offset) & 0xffffffff) == offset) by(bit_vector)
        requires id <= 0xffffffff, offset <= 0xffffffff;
}

proof fn disjoint(f: nat, g: nat, id: nat, off: nat)
    requires f < 1024, g < 1024, data(id), off < 0x100000000,
    ensures
        0 < token(f) <= 0xffffffffffffffff,
        (token(f) == token(g)) == (f == g),
        token(f) != id * 0x100000000 + off,
        slot(f) != id,
        slot(f) - 0x80000000 >= 1024,
{}

spec fn lookup(ids: Seq<nat>, ptr: nat) -> Option<nat>
    decreases ids.len()
{
    if ids.len() == 0 { None }
    else if token(ids[0]) == ptr { Some(ids[0]) }
    else { lookup(ids.drop_first(), ptr) }
}

proof fn exact(ids: Seq<nat>, ptr: nat, f: nat)
    ensures (lookup(ids, ptr) == Some(f)) == (ids.contains(f) && token(f) == ptr),
    decreases ids.len()
{
    if ids.len() > 0 {
        let tail = ids.drop_first();
        exact(tail, ptr, f);
        if ids.contains(f) {
            let i = choose|i: int| 0 <= i < ids.len() && ids[i] == f;
            if i > 0 { assert(tail[i-1] == f); }
        }
        if tail.contains(f) {
            let j = choose|j: int| 0 <= j < tail.len() && tail[j] == f;
            assert(ids[j+1] == f);
        }
    }
}

enum Decision { Depth, Invalid, Enter(nat) }

spec fn dispatch(ids: Seq<nat>, ptr: nat, depth: nat) -> Decision {
    if depth >= 63 { Decision::Depth }
    else {
        match lookup(ids, ptr) {
            None => Decision::Invalid,
            Some(f) => Decision::Enter(f),
        }
    }
}

proof fn call_guard(ids: Seq<nat>, ptr: nat, depth: nat, f: nat)
    ensures
        (dispatch(ids, ptr, depth) == Decision::Depth) == (depth >= 63),
        (dispatch(ids, ptr, depth) == Decision::Enter(f)) ==
            (depth + 1 < 64 && ids.contains(f) && token(f) == ptr),
        (dispatch(ids, ptr, depth) == Decision::Invalid) ==
            (depth < 63 && lookup(ids, ptr).is_none()),
{
    exact(ids, ptr, f);
    match lookup(ids, ptr) { None => (), Some(_) => () }
}

struct Frame {
    fid: nat,
    block: nat,
    resume: nat,
    prev: nat,
    mark: nat,
    regs: Seq<u64>,
    dest: Option<nat>,
}

spec fn valid(f: Frame) -> bool {
    &&& f.resume > 0
    &&& match f.dest { Some(d) => d < f.regs.len(), None => true }
}

spec fn stack_ok(st: Seq<Frame>) -> bool {
    &&& st.len() <= 63
    &&& forall|i: int| 0 <= i < st.len() ==> valid(#[trigger] st[i])
}

spec fn suspend(f: Frame, pos: nat, d: Option<nat>) -> Frame {
    Frame { resume: pos + 1, dest: d, ..f }
}

spec fn deliver(f: Frame, result: u64) -> Frame {
    match f.dest {
        Some(d) => Frame { regs: f.regs.update(d as int, result), ..f },
        None => f,
    }
}

proof fn push_pop(st: Seq<Frame>, f: Frame, pos: nat, d: Option<nat>, result: u64)
    requires stack_ok(st), st.len() < 63,
        match d { Some(i) => i < f.regs.len(), None => true },
    ensures ({
        let pending = st.push(suspend(f, pos, d));
        let parent = deliver(pending.last(), result);
        &&& stack_ok(pending)
        &&& pending.drop_last() == st
        &&& parent.fid == f.fid && parent.block == f.block
        &&& parent.prev == f.prev && parent.mark == f.mark
        &&& parent.resume == pos + 1
        &&& parent.regs.len() == f.regs.len()
        &&& forall|i: int| 0 <= i < f.regs.len() ==>
            #[trigger] parent.regs[i] == (if d == Some(i as nat) { result } else { f.regs[i] })
    }),
{
    let pending = st.push(suspend(f, pos, d));
    assert(pending.drop_last() =~= st);
    assert forall|i: int| 0 <= i < pending.len() implies valid(#[trigger] pending[i]) by {
        if i < st.len() { assert(pending[i] == st[i]); }
    }
    let parent = deliver(pending.last(), result);
    assert forall|i: int| 0 <= i < f.regs.len() implies
        #[trigger] parent.regs[i] == (if d == Some(i as nat) { result } else { f.regs[i] }) by {
        match d { None => (), Some(_) => () };
    }
}

proof fn restore(st: Seq<Frame>, result: u64)
    requires stack_ok(st), st.len() > 0,
    ensures stack_ok(st.drop_last()), valid(deliver(st.last(), result)),
        st.drop_last().len() + 1 == st.len(),
{
    assert(st.last() == st[st.len()-1]);
    assert forall|i: int| 0 <= i < st.drop_last().len() implies
        valid(#[trigger] st.drop_last()[i]) by {
        assert(st.drop_last()[i] == st[i]);
    }
    match st.last().dest { None => (), Some(_) => () }
}

// A nonempty caller stack, a real destination and two possible callbacks.
proof fn callback_witness()
{
    let f = Frame { fid: 1, block: 2, resume: 1, prev: 0, mark: 1,
        regs: seq![7u64, 8u64], dest: Some(0nat) };
    let st = seq![f];
    assert(stack_ok(st));
    let ids = seq![2nat, 3nat];
    call_guard(ids, token(3), st.len(), 3);
    assert(ids.contains(3)) by { assert(ids[1] == 3); }
    assert(dispatch(ids, token(3), st.len()) == Decision::Enter(3));
    assert(dispatch(ids, 0, 63) == Decision::Depth);
    push_pop(st, f, 4, Some(1nat), 99);
    let pending = st.push(suspend(f, 4, Some(1nat)));
    restore(pending, 99);
    assert(deliver(pending.last(), 99).regs =~= seq![7u64, 99u64]);
    disjoint(2, 3, 0xc0000000, 1);
}


// A chain of direct calls with a fixed, positive block cost and no
// earlier effects. A successful charge precedes each depth test.
spec fn depth_trap(depth: nat, fuel: nat, cost: nat) -> bool
    decreases 64 - depth,
{
    if fuel < cost { false }
    else if depth >= 63 { true }
    else { depth_trap(depth+1, (fuel-cost) as nat, cost) }
}

proof fn charge_order(depth: nat, fuel: nat, cost: nat)
    requires depth < 64, cost > 0,
    ensures depth_trap(depth,fuel,cost) == (fuel >= (64-depth)*cost),
    decreases 64 - depth,
{
    reveal_with_fuel(depth_trap, 2);
    if depth == 63 { assert((64-depth)*cost == cost) by(nonlinear_arith) requires depth == 63; }
    if depth < 63 {
        assert((64-depth)*cost == (64-(depth+1))*cost + cost) by(nonlinear_arith);
        if fuel >= cost {
            charge_order(depth+1,(fuel-cost) as nat,cost);
        } else {
            assert((64-depth)*cost >= cost) by(nonlinear_arith)
                requires depth < 64, cost > 0;
        }
    }
}

proof fn recursive_boundary(fuel: u64)
    ensures depth_trap(62,fuel as nat,2) == (fuel >= 4),
            depth_trap(0,fuel as nat,2) == (fuel >= 128),
{
    charge_order(62,fuel as nat,2);
    charge_order(0,fuel as nat,2);
}

// Saved callers are ordered from oldest to most recent. A cursor counts
// pending frames. The suffix above the cursor has already been examined.
spec fn scanned(h: Seq<Option<nat>>, cursor: nat) -> bool {
    &&& cursor <= h.len()
    &&& forall|i: int| cursor <= i < h.len() ==> #[trigger] h[i] == None
}

spec fn nearest(h: Seq<Option<nat>>, index: nat, target: nat) -> bool {
    &&& index < h.len()
    &&& h[index as int] == Some(target)
    &&& scanned(h, index + 1)
}

proof fn start_search(h: Seq<Option<nat>>)
    ensures scanned(h, h.len()),
{}

proof fn unwind_step(h: Seq<Option<nat>>, cursor: nat)
    requires scanned(h, cursor),
    ensures
        cursor == 0 ==> (forall|i: int| 0 <= i < h.len() ==> #[trigger] h[i] == None),
        cursor > 0 ==> match h[cursor - 1] {
            None => scanned(h, (cursor - 1) as nat),
            Some(target) => nearest(h, (cursor - 1) as nat, target),
        },
{
    if cursor > 0 && h[cursor - 1] == None {
        assert forall|i: int| cursor - 1 <= i < h.len() implies #[trigger] h[i] == None by {
            if i != cursor - 1 { assert(i >= cursor); }
        }
    }
}

proof fn unique_handler(h: Seq<Option<nat>>, i: nat, j: nat, t: nat, u: nat)
    requires nearest(h, i, t), nearest(h, j, u),
    ensures i == j, t == u,
{
    if i < j { assert(h[j as int] == None); }
    if j < i { assert(h[i as int] == None); }
}

spec fn land(f: Frame, target: nat) -> Frame {
    Frame { block: target, resume: 0, dest: None, ..f }
}

proof fn catch_transfer(f: Frame, target: nat, value: u64)
    ensures ({
        let caught = land(f, target);
        &&& caught.fid == f.fid && caught.prev == f.prev && caught.mark == f.mark
        &&& caught.block == target && caught.resume == 0
        &&& caught.dest == None && caught.regs == f.regs
        &&& deliver(caught, value) == caught
    }),
{}

}
fn main() {}
