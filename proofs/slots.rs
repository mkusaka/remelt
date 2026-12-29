#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

// Only events admitted by the private slot pass, with a fixed width per
// location. Values are already normalized to the width of their store.
enum Event {
    Write(int, int),
    Read(int),
}

spec fn related(mem: Map<int, u64>, names: Map<int, int>, values: spec_fn(int) -> u64) -> bool {
    &&& mem.dom() =~= names.dom()
    &&& forall|k: int| #[trigger] names.contains_key(k) ==>
        mem[k] == values(names[k])
}

// Follow the observed sequence of loads. A missing name models a load
// before the first matching store, which the implementation rejects.
spec fn same_reads(ops: Seq<Event>, mem: Map<int, u64>,
                   names: Map<int, int>, values: spec_fn(int) -> u64) -> bool
    decreases ops.len()
{
    if ops.len() == 0 { true }
    else {
        match ops[0] {
            Event::Write(k, r) =>
                same_reads(ops.drop_first(),
                    mem.insert(k, values(r)), names.insert(k, r), values),
            Event::Read(k) =>
                mem.contains_key(k) == names.contains_key(k)
                && (names.contains_key(k) ==> (
                    mem[k] == values(names[k])
                    && same_reads(ops.drop_first(), mem, names, values))),
        }
    }
}

proof fn simulate(ops: Seq<Event>, mem: Map<int, u64>,
                  names: Map<int, int>, values: spec_fn(int) -> u64)
    requires related(mem, names, values),
    ensures same_reads(ops, mem, names, values),
    decreases ops.len()
{
    if ops.len() > 0 {
        match ops[0] {
            Event::Write(k, r) => {
                let m = mem.insert(k, values(r));
                let n = names.insert(k, r);
                assert(m.dom() =~= n.dom());
                assert forall |i: int| #[trigger] n.contains_key(i)
                    implies m[i] == values(n[i]) by {
                    if i != k { assert(names.contains_key(i)); }
                }
                simulate(ops.drop_first(), m, n, values);
            },
            Event::Read(k) => {
                simulate(ops.drop_first(), mem, names, values);
            },
        }
    }
}

proof fn private_slots(ops: Seq<Event>, values: spec_fn(int) -> u64)
    ensures same_reads(ops, Map::empty(), Map::empty(), values),
{
    simulate(ops, Map::empty(), Map::empty(), values);
}

}
fn main() {}
