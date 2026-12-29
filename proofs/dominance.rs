#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

// Rename each node by reverse-postorder rank. The root has rank 0.
struct Tree {
    n: nat,
    up: spec_fn(nat) -> nat,
    enter: spec_fn(nat) -> nat,
    end: spec_fn(nat) -> nat,
}

spec fn covers(t: Tree, d: nat, b: nat) -> bool {
    (t.enter)(d) <= (t.enter)(b) < (t.end)(d)
}

// Local constraints on a completed DFS numbering. Between a parent and
// its next child, DFS has finished everything it started in the gap.
spec fn indexed(t: Tree) -> bool {
    &&& (t.enter)(0) == 0
    &&& forall|b: nat| b < t.n ==> #[trigger] (t.enter)(b) < (t.end)(b)
    &&& forall|b: nat| 0 < b < t.n ==> (
        #[trigger] (t.up)(b) < b && (t.enter)((t.up)(b)) < (t.enter)(b)
        && (t.end)(b) <= (t.end)((t.up)(b)))
    &&& forall|d: nat, b: nat| d < t.n && b < t.n
        && #[trigger] (t.enter)(d) == #[trigger] (t.enter)(b) ==> d == b
    &&& forall|d: nat, b: nat| d < t.n && b < t.n
        && #[trigger] covers(t, d, b) ==> (t.end)(b) <= (t.end)(d)
    &&& forall|d: nat, b: nat| d < t.n && 0 < b < t.n
        && (t.enter)(#[trigger] (t.up)(b)) < #[trigger] (t.enter)(d) < (t.enter)(b)
        ==> (t.end)(d) <= (t.enter)(b)
}

proof fn climb(t: Tree, d: nat, b: nat)
    requires indexed(t), d < t.n, 0 < b < t.n, d != b,
    ensures covers(t, d, b) == covers(t, d, (t.up)(b)),
{
    let p = (t.up)(b);
    assert(p < b);
    if covers(t, d, p) {
        assert((t.end)(p) <= (t.end)(d));
    }
    if covers(t, d, b) && (t.enter)(p) < (t.enter)(d) {
        assert((t.enter)(d) < (t.enter)(b));
        assert((t.end)(d) <= (t.enter)(b));
    }
}

spec fn ancestor(t: Tree, d: nat, b: nat) -> bool
    decreases b
{
    d == b || (0 < b && (t.up)(b) < b && ancestor(t, d, (t.up)(b)))
}

proof fn interval(t: Tree, d: nat, b: nat)
    requires indexed(t), d < t.n, b < t.n,
    ensures
        covers(t, d, b) == ancestor(t, d, b),
        covers(t, d, b) ==> d <= b,
    decreases b
{
    if d != b {
        if b == 0 {
            if covers(t, d, b) {
                assert((t.enter)(d) == (t.enter)(b));
                assert(d == b);
            }
        } else {
            climb(t, d, b);
            interval(t, d, (t.up)(b));
        }
    }
}

// The extra tests make this total on malformed inputs. They are unreachable
// under indexed(t) with valid endpoints.
spec fn meet(t: Tree, a: nat, b: nat) -> nat
    decreases a + b
{
    if a > b && (t.up)(a) < a { meet(t, (t.up)(a), b) }
    else if b > a && (t.up)(b) < b { meet(t, a, (t.up)(b)) }
    else { a }
}

proof fn common(t: Tree, a: nat, b: nat)
    requires indexed(t), a < t.n, b < t.n,
    ensures
        meet(t, a, b) < t.n,
        covers(t, meet(t, a, b), a),
        covers(t, meet(t, a, b), b),
    decreases a + b
{
    if a > b {
        let p = (t.up)(a);
        common(t, p, b);
        if meet(t, p, b) != a { climb(t, meet(t, p, b), a); }
    } else if b > a {
        let p = (t.up)(b);
        common(t, a, p);
        if meet(t, a, p) != b { climb(t, meet(t, a, p), b); }
    }
}

proof fn nearest(t: Tree, a: nat, b: nat, d: nat)
    requires indexed(t), a < t.n, b < t.n, d < t.n,
        covers(t, d, a), covers(t, d, b),
    ensures covers(t, d, meet(t, a, b)),
    decreases a + b
{
    if a > b {
        interval(t, d, b);
        climb(t, d, a);
        nearest(t, (t.up)(a), b, d);
    } else if b > a {
        interval(t, d, a);
        climb(t, d, b);
        nearest(t, a, (t.up)(b), d);
    }
}

// incoming[0] initializes the accumulator, then process each remaining
// predecessor in order. Keep the original accumulator covered as well.
spec fn combine(t: Tree, a: nat, rest: Seq<nat>) -> nat
    decreases rest.len()
{
    if rest.len() == 0 { a }
    else { combine(t, meet(t, a, rest[0]), rest.drop_first()) }
}

proof fn all_preds(t: Tree, a: nat, rest: Seq<nat>)
    requires indexed(t), a < t.n,
        forall|i: int| 0 <= i < rest.len() ==> #[trigger] rest[i] < t.n,
    ensures
        combine(t, a, rest) < t.n,
        covers(t, combine(t, a, rest), a),
        forall|i: int| 0 <= i < rest.len() ==>
            covers(t, combine(t, a, rest), #[trigger] rest[i]),
    decreases rest.len()
{
    if rest.len() > 0 {
        let m = meet(t, a, rest[0]);
        let tail = rest.drop_first();
        common(t, a, rest[0]);
        assert forall|i: int| 0 <= i < tail.len() implies #[trigger] tail[i] < t.n by {
            assert(tail[i] == rest[i+1]);
        }
        all_preds(t, m, tail);
        let d = combine(t, m, tail);
        assert(covers(t, d, m));
        assert((t.end)(m) <= (t.end)(d));
        assert forall|i: int| 0 <= i < rest.len() implies
            covers(t, combine(t, a, rest), #[trigger] rest[i]) by {
            if i > 0 { assert(tail[i-1] == rest[i]); }
        }
    }
}

type Preds = spec_fn(nat) -> Seq<nat>;

spec fn fixed(t: Tree, pred: Preds) -> bool {
    forall|b: nat| 0 < b < t.n ==> {
        let ins = #[trigger] pred(b);
        &&& ins.len() > 0
        &&& forall|i: int| 0 <= i < ins.len() ==> #[trigger] ins[i] < t.n
        &&& (t.up)(b) == combine(t, ins[0], ins.drop_first())
    }
}

proof fn edge(t: Tree, pred: Preds, b: nat, p: nat, d: nat)
    requires indexed(t), fixed(t, pred), 0 < b < t.n, d < t.n,
        pred(b).contains(p), covers(t, d, b), d != b,
    ensures p < t.n, covers(t, d, p),
{
    let ins = pred(b);
    let i = choose|i: int| 0 <= i < ins.len() && ins[i] == p;
    let tail = ins.drop_first();
    assert forall|j: int| 0 <= j < tail.len() implies #[trigger] tail[j] < t.n by {
        assert(tail[j] == ins[j+1]);
    }
    all_preds(t, ins[0], tail);
    if i > 0 { assert(tail[i-1] == p); }
    let parent = (t.up)(b);
    assert(covers(t, parent, p));
    climb(t, d, b);
    assert((t.end)(parent) <= (t.end)(d));
}

// A path is listed backwards, from the queried block to the entry.
spec fn path(pred: Preds, b: nat, rest: Seq<nat>) -> bool
    decreases rest.len()
{
    if rest.len() == 0 { b == 0 }
    else { b != 0 && pred(b).contains(rest[0]) && path(pred, rest[0], rest.drop_first()) }
}

proof fn sound(t: Tree, pred: Preds, b: nat, d: nat, rest: Seq<nat>)
    requires indexed(t), fixed(t, pred), b < t.n, d < t.n,
        path(pred, b, rest), covers(t, d, b),
    ensures d == b || rest.contains(d),
    decreases rest.len()
{
    if d != b {
        if b == 0 {
            assert((t.enter)(d) == (t.enter)(0));
            assert(d == 0);
        }
        assert(rest.len() > 0);
        edge(t, pred, b, rest[0], d);
        let tail = rest.drop_first();
        sound(t, pred, rest[0], d, tail);
        if d != rest[0] {
            let i = choose|i: int| 0 <= i < tail.len() && tail[i] == d;
            assert(rest[i+1] == d);
        }
    }
}
// Unknown parent slots initially carry the sentinel n. Once all are known,
// monotone sweeps can only decrease ranks. Count the remaining rank budget.
spec fn weight(v: Seq<nat>) -> nat
    decreases v.len()
{
    if v.len() == 0 { 0 } else { v[0] + weight(v.drop_first()) }
}

spec fn descends(a: Seq<nat>, b: Seq<nat>) -> bool {
    &&& a.len() == b.len()
    &&& forall|i: int| 0 <= i < a.len() ==> #[trigger] b[i] <= a[i]
}

proof fn progress(a: Seq<nat>, b: Seq<nat>)
    requires descends(a, b),
    ensures weight(b) <= weight(a), a != b ==> weight(b) < weight(a),
    decreases a.len()
{
    if a.len() > 0 {
        let x = a.drop_first();
        let y = b.drop_first();
        assert forall|i: int| 0 <= i < x.len() implies #[trigger] y[i] <= x[i] by {
            assert(y[i] == b[i+1]);
            assert(x[i] == a[i+1]);
        }
        progress(x, y);
        if a[0] == b[0] && x == y {
            assert(a =~= b) by {
                assert forall|i: int| 0 <= i < a.len() implies a[i] == b[i] by {
                    if i > 0 { assert(x[i-1] == a[i] && y[i-1] == b[i]); }
                }
            }
        }
    } else { assert(a =~= b); }
}

type Sweep = spec_fn(Seq<nat>) -> Seq<nat>;
type Inv = spec_fn(Seq<nat>) -> bool;

spec fn iterate(sweep: Sweep, v: Seq<nat>, k: nat) -> Seq<nat>
    decreases k
{
    if k == 0 { v } else { iterate(sweep, sweep(v), (k - 1) as nat) }
}

proof fn convergence(sweep: Sweep, inv: Inv, v: Seq<nat>, k: nat)
    requires
        inv(v),
        forall|a: Seq<nat>| #[trigger] inv(a) ==>
            (inv(sweep(a)) && descends(a, sweep(a))),
        k >= weight(v),
    ensures inv(iterate(sweep, v, k)),
        sweep(iterate(sweep, v, k)) == iterate(sweep, v, k),
    decreases k
{
    progress(v, sweep(v));
    if k > 0 {
        if sweep(v) != v {
            convergence(sweep, inv, sweep(v), (k - 1) as nat);
        } else {
            stable(sweep, v, k);
        }
    }
}

proof fn stable(sweep: Sweep, v: Seq<nat>, k: nat)
    requires sweep(v) == v,
    ensures iterate(sweep, v, k) == v,
    decreases k
{
    if k > 0 { stable(sweep, v, (k - 1) as nat); }
}

// Entry -> header -> body -> header. The back edge forces an actual meet.
proof fn loop_witness()
{
    let t = Tree {
        n: 3,
        up: |b: nat| if b == 2 { 1nat } else { 0nat },
        enter: |b: nat| b,
        end: |b: nat| 3nat,
    };
    let p = |b: nat| if b == 1 { seq![0nat, 2nat] }
        else if b == 2 { seq![1nat] } else { Seq::empty() };
    reveal_with_fuel(meet, 4);
    reveal_with_fuel(combine, 3);
    reveal_with_fuel(path, 6);
    assert(indexed(t));
    assert(fixed(t, p)) by {
        assert forall|b: nat| 0 < b < t.n implies {
            let ins = #[trigger] p(b);
            &&& ins.len() > 0
            &&& forall|i: int| 0 <= i < ins.len() ==> #[trigger] ins[i] < t.n
            &&& (t.up)(b) == combine(t, ins[0], ins.drop_first())
        } by {
            if b == 1 {
                assert(p(b).drop_first() =~= seq![2nat]);
                assert(seq![2nat].drop_first() =~= Seq::<nat>::empty());
            } else {
                assert(b == 2);
                assert(p(b).drop_first() =~= Seq::<nat>::empty());
            }
        }
    }
    let route = seq![1nat, 2nat, 1nat, 0nat];
    assert(p(1).contains(0)) by { assert(p(1)[0] == 0); }
    assert(p(1).contains(2)) by { assert(p(1)[1] == 2); }
    assert(p(2).contains(1)) by { assert(p(2)[0] == 1); }
    assert(path(p, 2, route));
    assert(covers(t, 1, 2) && !covers(t, 2, 1));
    sound(t, p, 2, 1, route);
}

}
fn main() {}
