#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

// An action summarizes the cost and outcome of a call on its actual input
// state, excluding the separately charged global installation.
struct Action {
    fuel: nat,
    cost: nat,
    success: bool,
}

spec fn passed(a: Action, initial: nat) -> bool {
    a.success && initial + a.cost <= a.fuel
}

// Model taking the live machine, refueling it, then reinstalling it only
// after execution succeeds. None denotes a permanently closed session.
spec fn execute(trace: Seq<Action>, k: nat, init: nat) -> Option<nat>
    decreases k
{
    if k == 0 { Some(0nat) }
    else {
        let a = trace[k-1];
        let fee = if k == 1 { init } else { 0nat };
        match execute(trace, (k-1) as nat, init) {
            None => None,
            Some(_) => {
                if a.fuel < fee { None }
                else {
                    let remaining = (a.fuel-fee) as nat;
                    if !a.success || remaining < a.cost { None }
                    else { Some((remaining-a.cost) as nat) }
                }
            }
        }
    }
}

spec fn valid(trace: Seq<Action>, k: nat, init: nat) -> bool {
    forall|i:int| 0 <= i < k ==>
        passed(#[trigger] trace[i], if i == 0 { init } else { 0nat })
}

proof fn history(trace: Seq<Action>, k: nat, init: nat)
    requires k <= trace.len(),
    ensures
        execute(trace,k,init) is Some <==> valid(trace,k,init),
        k > 0 && valid(trace,k,init) ==>
            execute(trace,k,init)->Some_0 + trace[k-1].cost +
                (if k == 1 { init } else { 0nat }) == trace[k-1].fuel,
    decreases k
{
    if k > 0 {
        let prev = (k-1) as nat;
        history(trace,prev,init);
        let fee = if k == 1 { init } else { 0nat };
        if valid(trace,k,init) {
            assert(passed(trace[k-1],fee));
            assert(valid(trace,prev,init));
        }
        if valid(trace,prev,init) && passed(trace[k-1],fee) {
            assert forall|i:int| 0 <= i < k implies
                passed(#[trigger] trace[i],if i == 0 { init } else { 0nat }) by {
                if i < prev {
                    assert(passed(trace[i],if i == 0 { init } else { 0nat }));
                }
            }
        }
    }
}

proof fn closed(trace: Seq<Action>, k: nat, n: nat, init: nat)
    requires k <= n <= trace.len(), execute(trace,k,init) is None,
    ensures execute(trace,n,init) is None,
{
    history(trace,k,init);
    history(trace,n,init);
    if valid(trace,n,init) {
        assert(valid(trace,k,init));
    }
}
}
fn main() {}
