#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

// The state includes registers, fuel, and terminal success or trap.
// A block action includes its charge and the simultaneous PHI commit
// for its chosen edge. The terminal rank n covers return and trap.
spec fn forward<S>(n:int, act:spec_fn(int,S) -> (int,S)) -> bool {
    forall |i:int, s:S| 0 <= i < n ==> i < (#[trigger] act(i,s)).0 <= n
}

// The guard implementation visits every position in topological order.
spec fn scan<S>(n:int, i:int, pc:int, s:S, act:spec_fn(int,S) -> (int,S)) -> S
    decreases n-i,
{
    if i >= n { s }
    else if i == pc {
        let (next,t) = act(i,s);
        scan(n,i+1,next,t,act)
    } else {
        scan(n,i+1,pc,s,act)
    }
}

// A labeled break skips directly to the target. The check on next
// makes this mathematical function total even for a non-forward plan.
spec fn jump<S>(n:int, pc:int, s:S, act:spec_fn(int,S) -> (int,S)) -> S
    decreases n-pc,
{
    if pc >= n { s }
    else {
        let (next,t) = act(pc,s);
        if pc < next <= n { jump(n,next,t,act) } else { t }
    }
}

proof fn correspondence<S>(n:int, i:int, pc:int, s:S, act:spec_fn(int,S) -> (int,S))
    requires 0 <= i <= pc <= n, forward(n,act),
    ensures scan(n,i,pc,s,act) == jump(n,pc,s,act),
    decreases n-i,
{
    if i < n {
        if i == pc {
            let (next,t) = act(i,s);
            correspondence(n,i+1,next,t,act);
        } else {
            correspondence(n,i+1,pc,s,act);
        }
    }
}

// At the start of rank i there are n-1-i enclosing labels,
// nearest first. Exiting the (pc-i)-th label leaves the exact
// nesting depth of the destination.
proof fn label_depth(n:int, i:int, pc:int)
    requires 0 <= i < pc < n,
    ensures 1 <= pc-i <= n-1-i, (n-1-i)-(pc-i) == n-1-pc,
{}
}
fn main() {}
