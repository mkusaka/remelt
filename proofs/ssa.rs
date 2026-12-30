#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

// The predecessor has been selected. An RHS can read any old register,
// including a destination of this same group of PHIs.
type File = spec_fn(int) -> u64;
type Rhs = spec_fn(int, File) -> u64;

spec fn stage(ds: Seq<int>, old: File, rhs: Rhs) -> Seq<(int, u64)> {
    Seq::new(ds.len(), |i: int| (ds[i], rhs(ds[i], old)))
}

spec fn drain(q: Seq<(int, u64)>, regs: File, r: int) -> u64
    decreases q.len()
{
    if q.len() == 0 { regs(r) }
    else {
        let pair = q[0];
        let next = |x: int| if x == pair.0 { pair.1 } else { regs(x) };
        drain(q.drop_first(), next, r)
    }
}

proof fn staged_suffix(ds: Seq<int>, old: File, rhs: Rhs, regs: File, r: int)
    ensures drain(stage(ds, old, rhs), regs, r) ==
        (if ds.contains(r) { rhs(r, old) } else { regs(r) }),
    decreases ds.len()
{
    if ds.len() > 0 {
        let tail = ds.drop_first();
        let q = stage(ds, old, rhs);
        assert(q.drop_first() =~= stage(tail, old, rhs));
        assert(ds.contains(r) == (ds[0] == r || tail.contains(r))) by {
            if ds.contains(r) {
                let i = choose|i: int| 0 <= i < ds.len() && ds[i] == r;
                if i > 0 { assert(tail[i-1] == r); }
            }
            if tail.contains(r) {
                let j = choose|j: int| 0 <= j < tail.len() && tail[j] == r;
                assert(ds[j+1] == r);
            }
        }
        let next = |x: int| if x == q[0].0 { q[0].1 } else { regs(x) };
        staged_suffix(tail, old, rhs, next, r);
    }
}

proof fn parallel_phi(ds: Seq<int>, old: File, rhs: Rhs, r: int)
    ensures drain(stage(ds, old, rhs), old, r) ==
        (if ds.contains(r) { rhs(r, old) } else { old(r) }),
{
    staged_suffix(ds, old, rhs, old, r);
}

// Branch chains for switch lowering. A table need only agree with the
// listed cases. Multiple keys may point at one destination.
spec fn chain(keys: Seq<u64>, target: spec_fn(u64) -> int, x: u64, fallback: int) -> int
    decreases keys.len()
{
    if keys.len() == 0 { fallback }
    else if keys[0] == x { target(keys[0]) }
    else { chain(keys.drop_first(), target, x, fallback) }
}

proof fn switch_destination(keys: Seq<u64>, target: spec_fn(u64) -> int, x: u64, fallback: int)
    ensures chain(keys, target, x, fallback) ==
        (if keys.contains(x) { target(x) } else { fallback }),
    decreases keys.len()
{
    if keys.len() > 0 && keys[0] != x {
        let tail = keys.drop_first();
        if keys.contains(x) {
            let i = choose|i: int| 0 <= i < keys.len() && keys[i] == x;
            assert(tail[i-1] == x);
        }
        if tail.contains(x) {
            let j = choose|j: int| 0 <= j < tail.len() && tail[j] == x;
            assert(keys[j+1] == x);
        }
        switch_destination(tail, target, x, fallback);
    }
}

// For a target, owner maps each rewritten predecessor back to the
// original switch. Duplicate original edges agree on every PHI operand.
type EdgeRhs = spec_fn(int, int, File) -> u64;

proof fn rewritten_phi(ds: Seq<int>, old: File, original: EdgeRhs,
                       rewritten: EdgeRhs, owner: spec_fn(int) -> int,
                       prev: int, r: int)
    requires forall|d: int| ds.contains(d) ==>
        #[trigger] rewritten(prev, d, old) == original(owner(prev), d, old),
    ensures ({
        let before = |d: int, f: File| original(owner(prev), d, f);
        let after = |d: int, f: File| rewritten(prev, d, f);
        drain(stage(ds, old, after), old, r) ==
            (if ds.contains(r) { before(r, old) } else { old(r) })
    }),
{
    let after = |d: int, f: File| rewritten(prev, d, f);
    parallel_phi(ds, old, after, r);
}

// A None result denotes poison. Payloads of poisoned registers are arbitrary.
type Cell = (u64, bool);
spec fn abstract_value(v: Cell) -> Option<u64> {
    if v.1 { None } else { Some(v.0) }
}

spec fn lowered_select(c: Cell, a: Cell, b: Cell) -> Cell {
    let take = c.0 != 0;
    (if take { a.0 } else { b.0 }, c.1 || (if take { a.1 } else { b.1 }))
}

proof fn select_refines(c: Cell, a: Cell, b: Cell)
    requires c.0 <= 1,
    ensures abstract_value(lowered_select(c, a, b)) ==
        match abstract_value(c) {
            None => None,
            Some(bit) => if bit == 1 { abstract_value(a) } else { abstract_value(b) },
        },
{}

proof fn total_binary(a: Cell, b: Cell, op: spec_fn(u64, u64) -> u64)
    ensures abstract_value((op(a.0, b.0), a.1 || b.1)) ==
        match (abstract_value(a), abstract_value(b)) {
            (Some(x), Some(y)) => Some(op(x, y)),
            _ => None,
        },
{}

proof fn total_ternary(a: Cell, b: Cell, c: Cell, op: spec_fn(u64,u64,u64) -> u64)
    ensures abstract_value((op(a.0,b.0,c.0), (a.1 || b.1) || c.1)) ==
        match (abstract_value(a),abstract_value(b),abstract_value(c)) {
            (Some(x),Some(y),Some(z)) => Some(op(x,y,z)),
            _ => None,
        },
{}

spec fn frozen(v: Cell) -> Cell {
    (if v.1 { 0u64 } else { v.0 }, false)
}

proof fn total_unary(a: Cell, op: spec_fn(u64) -> u64)
    ensures abstract_value((op(a.0), a.1)) ==
        match abstract_value(a) {
            Some(x) => Some(op(x)),
            None => None,
        },
{}

spec fn condition(test: bool, index: Cell) -> Cell {
    (if test { 1u64 } else { 0u64 }, index.1)
}

spec fn read_prefix(lanes: Seq<Cell>, index: Cell, n: int) -> Cell
    decreases n,
{
    if n <= 0 { (0u64, true) }
    else {
        lowered_select(condition(index.0 as int == n-1, index),
            lanes[n-1], read_prefix(lanes, index, n-1))
    }
}

proof fn dynamic_extract(lanes: Seq<Cell>, index: Cell, n: int)
    requires 0 <= n <= lanes.len(),
    ensures abstract_value(read_prefix(lanes, index, n)) ==
        if index.1 || index.0 as int >= n { None }
        else { abstract_value(lanes[index.0 as int]) },
    decreases n,
{
    if n > 0 { dynamic_extract(lanes, index, n-1); }
}

spec fn update_lane(lanes: Seq<Cell>, index: Cell, value: Cell, i: int) -> Cell {
    let selected = lowered_select(condition(index.0 as int == i, index), value, lanes[i]);
    lowered_select(condition((index.0 as int) < lanes.len(), index), selected, (0u64, true))
}

proof fn dynamic_insert(lanes: Seq<Cell>, index: Cell, value: Cell, i: int)
    requires 0 <= i < lanes.len(),
    ensures abstract_value(update_lane(lanes, index, value, i)) ==
        if index.1 || index.0 as int >= lanes.len() { None }
        else if index.0 as int == i { abstract_value(value) }
        else { abstract_value(lanes[i]) },
{}

proof fn freeze_refines(v: Cell)
    ensures
        abstract_value(frozen(v)) == Some(abstract_value(v).unwrap_or(0u64)),
        frozen(frozen(v)) == frozen(v),
{}

// A partial operation must never see a poison or invalid payload.
// Freeze selects zero when validity itself is poison. The result select
// still reads the original validity cell, including its shadow flag.
proof fn masked_conversion(a: Cell, accepts: spec_fn(u64) -> bool, cast: spec_fn(u64) -> u64)
    requires accepts(0u64),
    ensures ({
        let valid = condition(accepts(a.0), a);
        let safe = frozen(lowered_select(valid, a, (0u64, false)));
        let result = lowered_select(valid, (cast(safe.0), false), (0u64, true));
        !safe.1 && accepts(safe.0)
        && abstract_value(result) ==
            if a.1 || !accepts(a.0) { None } else { Some(cast(a.0)) }
    }),
{}

proof fn exceptional_unary(a: Cell, exceptional: u64, op: spec_fn(u64) -> u64)
    ensures ({
        let bad = condition(a.0 == exceptional, a);
        let result = lowered_select(bad, (0u64, true), (op(a.0), a.1));
        abstract_value(result) ==
            if a.1 || a.0 == exceptional { None } else { Some(op(a.0)) }
    }),
{}

proof fn guarded_count(a: Cell, b: Cell, w: u64)
    requires 1 <= w <= 64,
    ensures ({
        let bad = a.1 || b.1 || b.0 >= w;
        let count = if bad { 0u64 } else { b.0 };
        count < w && (!bad ==> count == b.0)
        && (!bad == (abstract_value(a).is_some() && abstract_value(b).is_some() && b.0 < w))
    }),
{}

}
fn main() {}
