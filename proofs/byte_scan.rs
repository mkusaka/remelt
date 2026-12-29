#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

// The optional second byte stream is used for comparison. An absent
// stream compares against a fixed key (zero for the length operations).
struct Scan {
    a: Seq<u8>,
    b: Option<Seq<u8>>,
    key: u8,
    stop_at_zero: bool,
}

spec fn ready(s: Scan, n: int) -> bool {
    0 <= n <= s.a.len() && (s.b is Some ==> n <= s.b->Some_0.len())
}

spec fn hit(s: Scan, i: int) -> bool {
    match s.b {
        Some(b) => s.a[i] != b[i],
        None => s.a[i] == s.key,
    }
}

spec fn stop(s: Scan, i: int) -> bool {
    hit(s,i) || (s.stop_at_zero && s.a[i] == 0)
}

spec fn scan(s: Scan, i: int, n: int) -> int
    decreases n-i,
{
    if i >= n || stop(s,i) { i } else { scan(s,i+1,n) }
}

proof fn first(s: Scan, i: int, n: int)
    requires ready(s,n), 0 <= i <= n,
    ensures
        i <= scan(s,i,n) <= n,
        scan(s,i,n) < n ==> stop(s,scan(s,i,n)),
        forall|k:int| i <= k < scan(s,i,n) ==> !stop(s,k),
    decreases n-i,
{
    if i < n && !stop(s,i) {
        first(s,i+1,n);
        assert forall|k:int| i <= k < scan(s,i,n) implies !stop(s,k) by {
            if k != i { assert(i+1 <= k < scan(s,i+1,n)); }
        }
    }
}

// A matching terminating zero is a successful strchr, even when the
// string ends at the first byte. For other keys a zero ends the search.
proof fn search(s: Scan, n: int, end: int)
    requires ready(s,n), s.b is None, s.stop_at_zero, 0 <= end < n, s.a[end] == 0,
    ensures
        scan(s,0,n) <= end,
        s.key == 0 ==> hit(s,scan(s,0,n)),
        !hit(s,scan(s,0,n)) ==> s.a[scan(s,0,n)] == 0,
        forall|k:int| 0 <= k < scan(s,0,n) ==> s.a[k] != 0 && s.a[k] != s.key,
{
    first(s,0,n);
    if end < scan(s,0,n) { assert(!stop(s,end)); }
    assert forall|k:int| 0 <= k < scan(s,0,n) implies s.a[k] != 0 && s.a[k] != s.key by {
        assert(!stop(s,k));
    }
}

proof fn comparison(s: Scan, n: int, b: Seq<u8>)
    requires ready(s,n), s.b == Some(b),
    ensures
        forall|k:int| 0 <= k < scan(s,0,n) ==> s.a[k] == b[k],
        scan(s,0,n) < n && s.a[scan(s,0,n)] == b[scan(s,0,n)] ==>
            s.stop_at_zero && s.a[scan(s,0,n)] == 0,
{
    first(s,0,n);
    assert forall|k:int| 0 <= k < scan(s,0,n) implies s.a[k] == b[k] by {
        assert(!stop(s,k));
    }
}

fn difference(x:u8,y:u8) -> (r:i32)
    ensures r == x as int - y as int,
            (r < 0) == (x < y), (r > 0) == (x > y), (r == 0) == (x == y),
{
    x as i32 - y as i32
}
}
fn main() {}
