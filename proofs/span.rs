#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

// The two sequences contain exactly the bytes preceding their NULs.
spec fn seek(r: Seq<u8>, j: int, x: u8) -> bool
    decreases r.len() - j
{
    if j < 0 || j >= r.len() { false }
    else { r[j] == x || seek(r, j+1, x) }
}

proof fn inner_scan(r: Seq<u8>, j: int, x: u8)
    requires 0 <= j <= r.len(),
    ensures seek(r,j,x) == exists|k:int| j <= k < r.len() && #[trigger] r[k] == x,
    decreases r.len() - j
{
    if j < r.len() {
        inner_scan(r,j+1,x);
        if r[j] == x {
            assert(exists|k:int| j <= k < r.len() && #[trigger] r[k] == x) by {
                assert(r[j] == x);
            }
        } else if exists|k:int| j <= k < r.len() && #[trigger] r[k] == x {
            let k = choose|k:int| j <= k < r.len() && #[trigger] r[k] == x;
            assert(j+1 <= k);
            assert(seek(r,j+1,x));
        }
    }
}

spec fn scan(s: Seq<u8>, r: Seq<u8>, i: int) -> int
    decreases s.len() - i
{
    if i < 0 || i >= s.len() || seek(r,0,s[i]) { i }
    else { scan(s,r,i+1) }
}

proof fn first_rejection(s: Seq<u8>, r: Seq<u8>, i: int)
    requires 0 <= i <= s.len(),
    ensures i <= scan(s,r,i) <= s.len(),
        forall|k:int,j:int| i <= k < scan(s,r,i) && 0 <= j < r.len() ==>
            #[trigger] s[k] != #[trigger] r[j],
        scan(s,r,i) < s.len() ==> exists|j:int| 0 <= j < r.len() &&
            #[trigger] r[j] == s[scan(s,r,i)],
    decreases s.len() - i
{
    if i < s.len() {
        inner_scan(r,0,s[i]);
        if !seek(r,0,s[i]) {
            first_rejection(s,r,i+1);
            assert forall|k:int,j:int| i <= k < scan(s,r,i) && 0 <= j < r.len()
                implies #[trigger] s[k] != #[trigger] r[j] by {
                if k == i && r[j] == s[i] {
                    assert(seek(r,0,s[i]));
                }
            }
        }
    }
}
}
fn main() {}
