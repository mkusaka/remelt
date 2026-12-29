#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

#[derive(PartialEq, Eq, Structural)]
struct Field {
    root: int,
    offset: int,
    bits: int,
}

spec fn contains(f: Field, r:int, i:int) -> bool {
    f.root == r && f.offset <= i < f.offset + (f.bits+7)/8
}

spec fn owns(table:IMap<(int,int),Field>, f:Field) -> bool {
    forall|i:int| contains(f,f.root,i) ==>
        #[trigger] table.contains_key((f.root,i)) && table[(f.root,i)] == f
}

// A successful store labels all bytes in its interval. The admission check
// rejects any existing owner other than the very same field.
spec fn admitted(table:IMap<(int,int),Field>, f:Field) -> bool {
    forall|i:int| contains(f,f.root,i) && #[trigger] table.contains_key((f.root,i))
        ==> table[(f.root,i)] == f
}

spec fn record(table:IMap<(int,int),Field>,f:Field) -> IMap<(int,int),Field> {
    IMap::new(|k:(int,int)| table.contains_key(k) || contains(f,k.0,k.1),
             |k:(int,int)| if contains(f,k.0,k.1) { f } else { table[k] })
}

proof fn store(table:IMap<(int,int),Field>, f:Field, g:Field)
    requires admitted(table,f), owns(table,g),
    ensures owns(record(table,f),f), owns(record(table,f),g),
        f != g ==> forall|i:int| #[trigger] contains(g,g.root,i) ==> !contains(f,g.root,i),
{
    let updated=record(table,f);
    assert forall|i:int| contains(f,f.root,i) implies
        #[trigger] updated.contains_key((f.root,i)) && updated[(f.root,i)] == f by {}
    assert forall|i:int| contains(g,g.root,i) implies
        #[trigger] updated.contains_key((g.root,i)) && updated[(g.root,i)] == g by {
        assert(table.contains_key((g.root,i)));
        if contains(f,g.root,i) { assert(f == g); }
    }
    if f != g {
        assert forall|i:int| #[trigger] contains(g,g.root,i) implies !contains(f,g.root,i) by {
            assert(table.contains_key((g.root,i)));
            if contains(f,g.root,i) { assert(f == g); }
        }
    }
}

proof fn distinct_offsets(f:Field, g:Field)
    requires f.root == g.root, f.offset < g.offset, 1 <= f.bits <= 64,
        1 <= g.bits <= 64, g.offset < f.offset + (f.bits+7)/8,
    ensures contains(f,g.root,g.offset) && contains(g,g.root,g.offset),
{}

proof fn valid_window(f:Field, size:int, i:int)
    requires 0 <= f.offset, 1 <= f.bits <= 64, f.offset + (f.bits+7)/8 <= size,
        contains(f,f.root,i),
    ensures 0 <= i < size, i < f.offset + 8,
{}
}
fn main() {}
