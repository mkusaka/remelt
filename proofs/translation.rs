#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

// Abstract state IDs can encode distinct source and target machine states.
// A step starts at a nonempty block and runs up to the next charged entry.
enum Action {
    Next(int),
    Return(u64),
    Trap(int),
}

struct Step {
    extra: nat, // block length minus one
    observed: int,
    action: Action,
}

type Machine = spec_fn(int) -> Step;
type Relation = spec_fn(int, int) -> bool;

enum Stop {
    Exhausted,
    Returned(u64),
    Trapped(int),
}

struct Trace {
    events: Seq<(nat, int)>,
    remaining: nat,
    stop: Stop,
}

spec fn run(m: Machine, s: int, fuel: nat) -> Trace
    decreases fuel
{
    let step = m(s);
    let cost = step.extra + 1;
    if fuel < cost {
        Trace { events: Seq::empty(), remaining: fuel, stop: Stop::Exhausted }
    } else {
        let left = (fuel - cost) as nat;
        let head = seq![(cost, step.observed)];
        match step.action {
            Action::Next(t) => {
                let tail = run(m, t, left);
                Trace { events: head + tail.events, remaining: tail.remaining, stop: tail.stop }
            },
            Action::Return(v) =>
                Trace { events: head, remaining: left, stop: Stop::Returned(v) },
            Action::Trap(e) =>
                Trace { events: head, remaining: left, stop: Stop::Trapped(e) },
        }
    }
}

spec fn matches_step(a: Step, b: Step, rel: Relation) -> bool {
    &&& a.extra == b.extra
    &&& a.observed == b.observed
    &&& match (a.action, b.action) {
        (Action::Next(x), Action::Next(y)) => rel(x, y),
        (Action::Return(x), Action::Return(y)) => x == y,
        (Action::Trap(x), Action::Trap(y)) => x == y,
        _ => false,
    }
}

spec fn simulates(a: Machine, b: Machine, rel: Relation) -> bool {
    forall|x: int, y: int| #[trigger] rel(x, y) ==> matches_step(a(x), b(y), rel)
}

proof fn finite_trace(a: Machine, b: Machine, rel: Relation, x: int, y: int, fuel: nat)
    requires simulates(a, b, rel), rel(x, y),
    ensures run(a, x, fuel) == run(b, y, fuel),
    decreases fuel
{
    assert(matches_step(a(x), b(y), rel));
    let cost = a(x).extra + 1;
    if fuel >= cost {
        match (a(x).action, b(y).action) {
            (Action::Next(i), Action::Next(j)) =>
                finite_trace(a, b, rel, i, j, (fuel - cost) as nat),
            _ => (),
        }
    }
}

proof fn pipeline(a: Machine, b: Machine, c: Machine, ab: Relation, bc: Relation,
                  x: int, y: int, z: int, fuel: nat)
    requires simulates(a, b, ab), simulates(b, c, bc), ab(x, y), bc(y, z),
    ensures run(a, x, fuel) == run(c, z, fuel),
{
    finite_trace(a, b, ab, x, y, fuel);
    finite_trace(b, c, bc, y, z, fuel);
}

proof fn charge_boundary(m: Machine, s: int, fuel: nat)
    ensures
        (run(m, s, fuel).events.len() == 0) == (fuel < m(s).extra + 1),
        fuel < m(s).extra + 1 ==> run(m, s, fuel).remaining == fuel
            && run(m, s, fuel).stop == Stop::Exhausted,
{
    if fuel >= m(s).extra + 1 {
        match m(s).action {
            Action::Next(_) => (),
            Action::Trap(_) => (),
            Action::Return(_) => (),
        }
    }
}

// If any budget reaches a terminal action, the amount it used is the
// exact threshold for all other budgets, including zero.
proof fn threshold(m: Machine, s: int, enough: nat, other: nat)
    requires run(m, s, enough).stop != Stop::Exhausted,
    ensures ({
        let reference = run(m, s, enough);
        let actual = run(m, s, other);
        let used = enough - reference.remaining;
        &&& 1 <= used <= enough
        &&& (actual.stop == Stop::Exhausted) == (other < used)
        &&& other >= used ==> (actual.stop == reference.stop
            && actual.events == reference.events && actual.remaining == other - used)
    }),
    decreases enough
{
    let cost = m(s).extra + 1;
    assert(enough >= cost);
    match m(s).action {
        Action::Next(t) => {
            threshold(m, t, (enough - cost) as nat, (other - cost) as nat);
        },
        _ => (),
    }
}

// Source expressions with already-resolved inputs. An Err from evaluation
// remains an instruction that traps, rather than a constant replacement.
enum Expr {
    Eval(Result<u64, int>),
    Select(u64, u64, u64),
    Cmp(int, u64, u64, u64), // predicate, value, upper bound, constant
    Noop,
}

spec fn cmp(pred: int, x: u64, k: u64) -> bool {
    if pred == 0 { x < k }
    else if pred == 1 { x <= k }
    else if pred == 2 { x != k }
    else if pred == 3 { x >= k }
    else if pred == 4 { x > k }
    else { x == k }
}

spec fn eval(e: Expr, prev: u64) -> Result<u64, int> {
    match e {
        Expr::Eval(v) => v,
        Expr::Select(c, x, y) => Ok(if c != 0 { x } else { y }),
        Expr::Cmp(p, x, _, k) => Ok(if cmp(p, x, k) { 1u64 } else { 0u64 }),
        Expr::Noop => Ok(prev),
    }
}

spec fn narrow(e: Expr) -> Expr {
    match e {
        Expr::Cmp(p, _, hi, k) if hi < k => {
            let v = if p == 0 || p == 1 || p == 2 { 1u64 } else { 0u64 };
            Expr::Select(1, v, v)
        },
        _ => e,
    }
}

spec fn fold(e: Expr) -> Expr {
    match e {
        Expr::Eval(Ok(v)) => Expr::Select(1, v, v),
        _ => e,
    }
}

spec fn valid(e: Expr) -> bool {
    match e {
        Expr::Cmp(_, x, hi, _) => x <= hi,
        _ => true,
    }
}

proof fn local(e: Expr, prev: u64)
    requires valid(e),
    ensures eval(fold(narrow(e)), prev) == eval(e, prev),
{
    match e {
        Expr::Eval(Ok(_)) => (),
        Expr::Eval(Err(_)) => (),
        Expr::Cmp(_, _, _, _) => (),
        _ => (),
    }
}

spec fn block(es: Seq<Expr>, old: u64) -> Result<u64, int>
    decreases es.len()
{
    if es.len() == 0 { Ok(old) }
    else {
        match eval(es[0], old) {
            Ok(v) => block(es.drop_first(), v),
            Err(t) => Err(t),
        }
    }
}

spec fn rewrite(es: Seq<Expr>) -> Seq<Expr> {
    Seq::new(es.len(), |i: int| fold(narrow(es[i])))
}

proof fn local_sequence(es: Seq<Expr>, prev: u64)
    requires forall|i: int| 0 <= i < es.len() ==> valid(#[trigger] es[i]),
    ensures
        rewrite(es).len() == es.len(),
        block(rewrite(es), prev) == block(es, prev),
    decreases es.len()
{
    if es.len() > 0 {
        local(es[0], prev);
        let tail = es.drop_first();
        assert(rewrite(es).drop_first() =~= rewrite(tail));
        assert forall|i: int| 0 <= i < tail.len() implies valid(#[trigger] tail[i]) by {
            assert(tail[i] == es[i + 1]);
        }
        match eval(es[0], prev) {
            Ok(v) => local_sequence(tail, v),
            Err(_) => (),
        }
    }
}

// The outer dispatch key preserves the function, and the inner match keeps
// the original block and continuation IDs.
proof fn pc_group(pc: nat, blocks: nat)
    requires pc < blocks,
    ensures
        pc / 32 < (blocks + 31) / 32,
        (pc / 32) * 32 <= pc < (pc / 32 + 1) * 32,
{}

// A helper sees the full PC, including the continuation, even though the
// outer key only uses the function and the group. The current helper can
// be arbitrary, for example after returning to a different caller.
type Pc = (nat, nat, nat);
type Group = (nat, nat);
type Helper = spec_fn(Group, Pc, int) -> Step;

spec fn routed(pc: spec_fn(int) -> Pc, body: Helper) -> Machine {
    |s: int| body((pc(s).0, pc(s).1 / 32), pc(s), s)
}

spec fn reused(pc: spec_fn(int) -> Pc, current: spec_fn(int) -> Group,
               body: Helper) -> Machine {
    |s: int| {
        let p = pc(s);
        let g = current(s);
        if p.0 == g.0 && p.1 / 32 == g.1 { body(g, p, s) }
        else { routed(pc, body)(s) }
    }
}

proof fn local_dispatch(pc: spec_fn(int) -> Pc, current: spec_fn(int) -> Group,
                        body: Helper, start: int, fuel: nat)
    ensures run(routed(pc, body), start, fuel) == run(reused(pc, current, body), start, fuel),
{
    let a = routed(pc, body);
    let b = reused(pc, current, body);
    let same = |x: int, y: int| x == y;
    assert forall|x: int, y: int| #[trigger] same(x, y)
        implies matches_step(a(x), b(y), same) by {
        assert(a(x) == b(y));
        match a(x).action {
            Action::Next(_) => (),
            Action::Return(_) => (),
            Action::Trap(_) => (),
        };
    }
    finite_trace(a, b, same, start, start, fuel);
}

// A local loop has a fixed function and header, and predicts the next
// branch target (header or adjacent latch). Ordinary branches clear the
// continuation. A failed prediction returns to the complete dispatcher.
type LocalBranch = (nat, nat, nat);
spec fn predicted(pc: spec_fn(int) -> Pc, branch: spec_fn(int) -> Option<LocalBranch>,
                  body: Helper) -> Machine {
    |s:int| match branch(s) {
        Some((f, header, target)) if pc(s).1 == target =>
            body((f, header / 32), (f, target, 0), s),
        _ => routed(pc, body)(s),
    }
}

proof fn branch_dispatch(pc: spec_fn(int) -> Pc, branch: spec_fn(int) -> Option<LocalBranch>,
                         body: Helper, start: int, fuel: nat)
    requires forall|s:int| match #[trigger] branch(s) {
        Some((f, header, target)) => pc(s).0 == f && pc(s).2 == 0 &&
            (target == header || (target == header+1 && header%32 < 31)),
        None => true,
    },
    ensures run(routed(pc,body),start,fuel) == run(predicted(pc,branch,body),start,fuel),
{
    let a = routed(pc,body);
    let b = predicted(pc,branch,body);
    let same = |x:int,y:int| x == y;
    assert forall|x:int,y:int| #[trigger] same(x,y)
        implies matches_step(a(x),b(y),same) by {
        if let Some((f, header, target)) = branch(x) {
            assert(header / 32 == target / 32);
            if pc(x).1 == target {
                assert(pc(x) == (f,target,0));
            }
        }
        assert(a(x) == b(y));
        match a(x).action {
            Action::Next(_) => (),
            Action::Return(_) => (),
            Action::Trap(_) => (),
        };
    }
    finite_trace(a,b,same,start,start,fuel);
}

// Two charged entries, with distinct state encodings in each stage.
spec fn example(base: int, fail: bool) -> Machine {
    |s: int| if s == base {
        Step { extra: 1, observed: 7, action: Action::Next(base + 1) }
    } else {
        Step { extra: 2, observed: 9, action:
            if fail { Action::Trap(22) } else { Action::Return(42) } }
    }
}

proof fn pipeline_witness(fail: bool)
{
    let a = example(0, fail);
    let b = example(10, fail);
    let c = example(20, fail);
    let shift = |x: int, y: int| y == x + 10;
    assert(simulates(a, b, shift));
    assert(simulates(b, c, shift));
    pipeline(a, b, c, shift, shift, 0, 10, 20, 5);
    pipeline(a, b, c, shift, shift, 0, 10, 20, 4);
    reveal_with_fuel(run, 3);
    assert(run(a, 0, 5).remaining == 0);
    assert(run(a, 0, 5).events.len() == 2);
    assert(run(a, 0, 5).stop == if fail { Stop::Trapped(22) } else { Stop::Returned(42) });
    threshold(a, 0, 5, 4);
    assert(run(c, 20, 4).stop == Stop::Exhausted);
}

}
fn main() {}
