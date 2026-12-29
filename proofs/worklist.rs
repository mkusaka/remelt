#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

// A multiset of pending destinations can contain duplicates. Abstract
// membership as a set and track the queue length separately for progress.
struct Graph {
    nodes: Set<int>,
    seeds: Set<int>,
    out: spec_fn(int) -> Set<int>,
}

spec fn closed(g: Graph, c: Set<int>) -> bool {
    &&& g.seeds.subset_of(c)
    &&& forall|i:int| c.contains(i) ==> (g.out)(i).subset_of(c)
}

spec fn inv(g: Graph, seen: Set<int>, queue: Set<int>, c: Set<int>) -> bool {
    let found = seen.union(queue);
    &&& g.seeds.subset_of(found)
    &&& found.subset_of(c)
    &&& forall|i:int| seen.contains(i) ==> (g.out)(i).subset_of(found)
}

proof fn initial(g: Graph, c: Set<int>)
    requires closed(g,c),
    ensures inv(g, Set::empty(), g.seeds, c),
{}

proof fn pop(g: Graph, c: Set<int>, seen: Set<int>, rest: Set<int>, d: int)
    requires closed(g,c), inv(g,seen,rest.insert(d),c),
    ensures
        seen.contains(d) ==> inv(g,seen,rest,c),
        !seen.contains(d) ==> inv(g,seen.insert(d),rest.union((g.out)(d)),c),
{
    let found = seen.union(rest.insert(d));
    if seen.contains(d) {
        assert(found =~= seen.union(rest));
    } else {
        assert(c.contains(d));
        assert((g.out)(d).subset_of(c));
        let next = seen.insert(d).union(rest.union((g.out)(d)));
        assert(found.subset_of(next));
        assert forall|i:int| seen.insert(d).contains(i) implies (g.out)(i).subset_of(next) by {
            if i != d { assert((g.out)(i).subset_of(found)); }
        }
    }
}

// The invariant holds for every closed superset C of the seeds.
proof fn finish(g: Graph, c: Set<int>, seen: Set<int>)
    requires inv(g,seen,Set::empty(),c),
    ensures closed(g,seen), seen.subset_of(c),
{
    assert(seen.union(Set::empty()) =~= seen);
}

// A fresh destination consumes one remaining vertex regardless of its
// fanout. An already-flagged destination only removes one queue item.
proof fn progress(g: Graph, unseen: Set<int>, d:int, pending:nat, pushed:nat)
    requires pending > 0, g.nodes.contains(d),
             !unseen.contains(d) ==> pushed == 0,
    ensures
        unseen.remove(d).len() < unseen.len() ||
        (unseen.remove(d).len() == unseen.len() && pending - 1 + pushed < pending),
{
    if unseen.contains(d) {
        assert(unseen.remove(d).len() + 1 == unseen.len());
    } else {
        assert(unseen.remove(d) =~= unseen);
    }
}

proof fn accounting(g: Graph, seen: Set<int>, d:int, pending:nat, pushed:nat)
    requires seen.subset_of(g.nodes), g.nodes.contains(d), pending > 0,
             seen.contains(d) ==> pushed == 0,
    ensures
        seen.insert(d).subset_of(g.nodes),
        seen.insert(d).len() <= g.nodes.len(),
        seen.insert(d).len() == seen.len() + (if seen.contains(d) { 0int } else { 1int }),
        g.nodes.difference(seen.insert(d)).len() < g.nodes.difference(seen).len() ||
        (g.nodes.difference(seen.insert(d)).len() == g.nodes.difference(seen).len()
            && pending - 1 + pushed < pending),
{
    let unseen = g.nodes.difference(seen);
    assert(g.nodes.difference(seen.insert(d)) =~= unseen.remove(d));
    assert(seen.insert(d).subset_of(g.nodes));
    vstd::set_lib::lemma_len_subset(seen.insert(d),g.nodes);
    progress(g,unseen,d,pending,pushed);
}

proof fn witness() {
    let s = set![3int];
    let g = Graph { nodes: s, seeds: s, out: |i:int| if i == 3 { s } else { Set::empty() } };
    assert(closed(g,s));
    initial(g,s);
    pop(g,s,Set::empty(),Set::empty(),3);
    pop(g,s,s,Set::empty(),3);
    finish(g,s,s);
    accounting(g,Set::empty(),3,1,1);
    accounting(g,s,3,1,0);
}
}
fn main() {}
