#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

// Names are abstract equality keys. The parser rejects duplicate globals
// and code/data name conflicts before returning an accepted module.
struct Decl {
    name: int,
    writable: bool,
}

spec fn unique(d: Seq<Decl>) -> bool {
    forall|i: int, j: int| 0 <= i < j < d.len() ==> d[i].name != d[j].name
}

// The two counters in the name-indexing pass, before declaration n.
spec fn count(d: Seq<Decl>, n: nat, w: bool) -> nat
    decreases n
{
    if n == 0 || n > d.len() { 0 }
    else { count(d, (n-1) as nat, w) + if d[n-1].writable == w { 1nat } else { 0nat } }
}

spec fn index(d: Seq<Decl>, i: int) -> int {
    count(d, i as nat, d[i].writable) + if d[i].writable { 0x4000_0000int } else { 0int }
}

// A lookup after n insertions. A fully populated table is used even
// when resolving the first initializer.
spec fn lookup(d: Seq<Decl>, n: nat, key: int) -> Option<int>
    decreases n
{
    if n == 0 || n > d.len() { None }
    else if d[n-1].name == key { Some(index(d, n-1)) }
    else { lookup(d, (n-1) as nat, key) }
}

// The materializer independently appends each declaration to its buffer.
// Its name labels the allocation, regardless of its actual byte contents.
spec fn buffer(d: Seq<Decl>, n: nat, w: bool) -> Seq<int>
    decreases n
{
    if n == 0 || n > d.len() { Seq::empty() }
    else {
        let prior = buffer(d, (n-1) as nat, w);
        if d[n-1].writable == w { prior.push(d[n-1].name) } else { prior }
    }
}

proof fn prefix_length(d: Seq<Decl>, n: nat, w: bool)
    requires n <= d.len(),
    ensures count(d,n,w) == buffer(d,n,w).len(), count(d,n,w) <= n,
    decreases n
{
    if n > 0 { prefix_length(d, (n-1) as nat, w); }
}

proof fn stable_slot(d: Seq<Decl>, i: int, n: nat)
    requires unique(d), 0 <= i < n <= d.len(),
    ensures
        lookup(d,n,d[i].name) == Some(index(d,i)),
        ({
            let w = d[i].writable;
            let slot = count(d,i as nat,w);
            let values = buffer(d,n,w);
            slot < values.len() && values[slot as int] == d[i].name
        }),
    decreases n
{
    let w = d[i].writable;
    if i == n-1 {
        prefix_length(d, i as nat, w);
    } else {
        assert(d[i].name != d[n-1].name);
        stable_slot(d, i, (n-1) as nat);
    }
}

spec fn base(w: bool) -> int {
    if w { 0xc000_0000int } else { 0x8000_0000int }
}

spec fn allocation(d: Seq<Decl>, i: int) -> int {
    0x8000_0000int + index(d,i)
}

proof fn resolve_symbol(d: Seq<Decl>, i: int)
    requires unique(d), 0 <= i < d.len() <= 1024,
    ensures
        lookup(d,d.len(),d[i].name) == Some(index(d,i)),
        ({
            let w = d[i].writable;
            let id = allocation(d,i);
            let values = buffer(d,d.len(),w);
            base(w) <= id < base(w) + 1024
            && 0 <= id - base(w) < values.len()
            && values[id - base(w)] == d[i].name
        }),
{
    prefix_length(d, i as nat, d[i].writable);
    stable_slot(d, i, d.len());
}

proof fn disjoint_names(d: Seq<Decl>, i: int, j: int)
    requires unique(d), 0 <= i < j < d.len() <= 1024,
    ensures allocation(d,i) != allocation(d,j),
{
    resolve_symbol(d,i);
    resolve_symbol(d,j);
    assert(d[i].name != d[j].name);
}

// A data ID is separate from null, dynamic storage, block labels and
// function tokens. A byte offset in the low word cannot cross partitions.
proof fn partitions(d: Seq<Decl>, i: int, offset: int)
    requires unique(d), 0 <= i < d.len() <= 1024, 0 <= offset < 0x1_0000_0000int,
    ensures ({
        let id = allocation(d,i);
        let token = id * 0x1_0000_0000int + offset;
        0x8000_0000int <= id <= 0xffff_ffffint
        && (id < 0xa000_0000int || id >= 0xc000_0000int)
        && 0 < token <= 0xffff_ffff_ffff_ffffint
        && token / 0x1_0000_0000int == id
        && token % 0x1_0000_0000int == offset
    }),
{
    resolve_symbol(d,i);
}
}
fn main() {}
