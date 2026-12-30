#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

// Names are abstract equality keys. The parser rejects duplicate globals
// and code/data name conflicts before returning an accepted module.
struct Decl {
    name: int,
    writable: bool,
    local: bool,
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

// Key zero denotes the empty name. The manifest is collected before any
// declaration is indexed. A repeated key fails at its second insertion.
spec fn manifest(keys: Seq<int>) -> bool {
    keys.len() <= 1024
    && (forall|i:int| 0 <= i < keys.len() ==> #[trigger] keys[i] != 0)
    && (forall|i:int,j:int| 0 <= i < j < keys.len() ==> keys[i] != keys[j])
}

// Given a unique declaration prefix, a requested name remains pending
// exactly until its first insertion into the global index.
spec fn pending(d: Seq<Decl>, keys: Seq<int>, n: nat, key: int) -> bool {
    keys.contains(key) && lookup(d,n,key) is None
}

spec fn accepted(d: Seq<Decl>, keys: Seq<int>) -> bool {
    manifest(keys) && unique(d) && d.len() <= 1024
    && (forall|i:int| 0 <= i < d.len() ==>
        (pending(d,keys,i as nat,d[i].name) == (d[i].writable && !d[i].local)))
    && (forall|key:int| !pending(d,keys,d.len(),key))
}

proof fn insert_once(keys: Seq<int>, key: int)
    requires manifest(keys),
    ensures manifest(keys.push(key)) <==>
        keys.len() < 1024 && key != 0 && !keys.contains(key),
{
    let next = keys.push(key);
    let n = keys.len() as int;
    assert(next[n] == key);
    if manifest(next) {
        if keys.contains(key) {
            let i = choose|i:int| 0 <= i < n && keys[i] == key;
            assert(next[i] != next[n]);
        }
    } else if keys.len() < 1024 && key != 0 && !keys.contains(key) {
        assert forall|i:int| 0 <= i < next.len() implies #[trigger] next[i] != 0 by {
            if i < n { assert(keys[i] != 0); }
        }
        assert forall|i:int, j:int| 0 <= i < j < next.len() implies
            next[i] != next[j] by {
            if j < n {
                assert(keys[i] != keys[j]);
            } else {
                assert(keys[i] != key);
            }
        }
    }
}

proof fn consume(d: Seq<Decl>, keys: Seq<int>, n: nat, key: int)
    requires n < d.len(),
    ensures pending(d,keys,n+1,key) <==>
        pending(d,keys,n,key) && d[n as int].name != key,
{}

proof fn missing_prefix(d: Seq<Decl>, i: int, n: nat)
    requires unique(d), 0 <= n <= i < d.len(),
    ensures lookup(d,n,d[i].name) is None,
    decreases n
{
    if n > 0 {
        assert(d[n-1].name != d[i].name);
        missing_prefix(d,i,(n-1) as nat);
    }
}

proof fn selection(d: Seq<Decl>, keys: Seq<int>, i: int)
    requires accepted(d,keys), 0 <= i < d.len(),
    ensures
        keys.contains(d[i].name) <==> d[i].writable && !d[i].local,
        !pending(d,keys,(i+1) as nat,d[i].name),
        lookup(d,d.len(),d[i].name) == Some(index(d,i)),
{
    missing_prefix(d,i,i as nat);
    assert(pending(d,keys,i as nat,d[i].name) == (d[i].writable && !d[i].local));
    consume(d,keys,i as nat,d[i].name);
    resolve_symbol(d,i);
}

proof fn find_declaration(d: Seq<Decl>, key: int, n: nat)
    requires n <= d.len(), lookup(d,n,key) is Some,
    ensures exists|i:int| 0 <= i < n && d[i].name == key,
    decreases n
{
    if n > 0 {
        if d[n-1].name == key {
            assert(exists|i:int| 0 <= i < n && d[i].name == key);
        } else {
            find_declaration(d,key,(n-1) as nat);
        }
    }
}

// A selected name must resolve to the exact writable materialization
// slot, regardless of the order in which the user listed the names.
proof fn guest_lookup(d: Seq<Decl>, keys: Seq<int>, key: int) -> (slot: int)
    requires accepted(d,keys), keys.contains(key),
    ensures
        0 <= slot < buffer(d,d.len(),true).len(),
        buffer(d,d.len(),true)[slot] == key,
        lookup(d,d.len(),key) == Some(0x4000_0000int + slot),
{
    assert(!pending(d,keys,d.len(),key));
    find_declaration(d,key,d.len());
    let i = choose|i:int| 0 <= i < d.len() && d[i].name == key;
    selection(d,keys,i);
    resolve_symbol(d,i);
    count(d,i as nat,true) as int
}

type Instance = Seq<Seq<u8>>;

proof fn isolated_write(d: Seq<Decl>, keys: Seq<int>, key: int,
                        machines: Seq<Instance>, owner: int, other: int, data: Seq<u8>)
    requires
        accepted(d,keys), keys.contains(key),
        0 <= owner < machines.len(), 0 <= other < machines.len(), owner != other,
        machines[owner].len() == buffer(d,d.len(),true).len(),
    ensures ({
        let slot = lookup(d,d.len(),key)->Some_0 - 0x4000_0000int;
        let updated = machines.update(owner,machines[owner].update(slot,data));
        &&& updated[other] == machines[other]
        &&& updated[owner][slot] == data
        &&& forall|i:int| 0 <= i < machines[owner].len() && i != slot ==>
            updated[owner][i] == machines[owner][i]
    }),
{
    let s = guest_lookup(d,keys,key);
    assert(lookup(d,d.len(),key)->Some_0 - 0x4000_0000int == s);
}
}
fn main() {}
