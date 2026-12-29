#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

spec fn distance(x:int, z:int, down:bool, post:bool) -> int {
    (if down { x-z } else { z-x }) - (if post { 1int } else { 0int })
}

spec fn observed(x:int, k:int, down:bool, post:bool) -> int {
    let step = k + (if post { 1int } else { 0int });
    if down { x-step } else { x+step }
}

// If an integer has two quotient/remainder decompositions with canonical
// residues, then both quotients coincide.
proof fn unique(m:int, a:int, b:int)
    requires 0 < m, -m < m*a - m*b < m,
    ensures a == b,
{
    if a < b {
        assert(m*a + m <= m*b) by(nonlinear_arith)
            requires a < b, m>0;
    }
    if b < a {
        assert(m*b + m <= m*a) by(nonlinear_arith)
            requires b < a, m>0;
    }
}

proof fn residue(m:int, q:int, r:int)
    requires 0 < m, 0 <= r < m,
    ensures (m*q+r)%m == r,
{
    let n = m*q+r;
    vstd::arithmetic::div_mod::lemma_fundamental_div_mod(n,m);
    assert(0 <= n%m < m);
    unique(m, q, n/m);
}

// With a unit step and fixed bound, the exit comparison is false on
// every earlier visit and true on exactly the peeled final visit.
proof fn first_exit(m:int, x:int, z:int, down:bool, post:bool, k:int)
    requires m > 1, 0 <= x < m, 0 <= z < m,
             0 <= k <= distance(x,z,down,post)%m,
    ensures (observed(x,k,down,post)%m == z) == (k == distance(x,z,down,post)%m),
{
    let d = distance(x,z,down,post);
    let q = d/m;
    let r = d%m;
    vstd::arithmetic::div_mod::lemma_fundamental_div_mod(d,m);
    assert(0 <= r < m);
    let y = observed(x,k,down,post);
    let s = if down { q } else { -q };
    assert(y-z == m*s + (if down { r-k } else { k-r })) by {
        assert(m*(-q) == -(m*q)) by(nonlinear_arith);
    }
    if k == r {
        residue(m, s, z);
    } else if y%m == z {
        vstd::arithmetic::div_mod::lemma_fundamental_div_mod(y,m);
        unique(m,s,y/m);
    }
}

// For a positive stride dividing the full modulus, separate the fixed
// low bits from the upper unit-step counter, including negative indices.
proof fn scaled(s:int, m:int, y:int, lo:int)
    requires s > 0, m > 1, 0 <= lo < s,
    ensures (s*y + lo) % (s*m) == s*(y%m)+lo,
{
    vstd::arithmetic::div_mod::lemma_fundamental_div_mod(y,m);
    let q = y/m;
    let r = y%m;
    assert(0 <= r < m);
    assert(s*m > 0 && 0 <= s*r+lo < s*m) by(nonlinear_arith)
        requires s>0, m>1, 0<=lo<s, 0<=r<m;
    assert(s*y+lo == (s*m)*q+(s*r+lo)) by(nonlinear_arith)
        requires y == m*q+r;
    residue(s*m,q,s*r+lo);
}

// Comparing values with different low bits can never reach the exit.
// For equal low bits the quotient counter has the same first exit
// as the full-width strided execution.
proof fn stride_exit(s:int, m:int, x:int, z:int, a:int, b:int, down:bool, post:bool, k:int)
    requires s > 0, m > 1, 0 <= x < m, 0 <= z < m,
             0 <= a < s, 0 <= b < s, 0 <= k,
             a == b ==> k <= distance(x,z,down,post)%m,
    ensures ((s*observed(x,k,down,post)+a)%(s*m) == s*z+b) ==
        (a == b && k == distance(x,z,down,post)%m),
{
    let y = observed(x,k,down,post);
    scaled(s,m,y,a);
    if (s*y+a)%(s*m) == s*z+b {
        unique(s,y%m,z);
        assert(a == b);
    }
    if a == b {
        first_exit(m,x,z,down,post,k);
    }
}

// Fuel failure leaves the same residue as repeatedly charging cost.
// Use an unbounded trip count until the guard guarantees it fits u64.
proof fn precharge(fuel:int, cost:int, repeats:int)
    requires 0 <= fuel <= u64::MAX, cost > 0, repeats >= 0,
    ensures
        (repeats < fuel/cost) == ((repeats+1)*cost <= fuel),
        repeats < fuel/cost ==> 1 <= repeats+1 <= u64::MAX,
        repeats < fuel/cost ==> 0 <= fuel-(repeats+1)*cost <= u64::MAX,
        fuel%cost == fuel-(fuel/cost)*cost,
        0 <= fuel%cost < cost,
{
    let q = fuel/cost;
    let r = fuel%cost;
    vstd::arithmetic::div_mod::lemma_fundamental_div_mod(fuel,cost);
    assert(0 <= r < cost);
    assert(cost*q == q*cost) by(nonlinear_arith);
    if repeats < q {
        assert(1 <= repeats+1 <= (repeats+1)*cost <= fuel) by(nonlinear_arith)
            requires repeats >= 0, cost > 0, repeats < q, fuel == cost*q+r, r >= 0;
    } else {
        assert((repeats+1)*cost > fuel) by(nonlinear_arith)
            requires repeats >= q, cost > 0, fuel == cost*q+r, r < cost;
    }
}
}
fn main() {}
