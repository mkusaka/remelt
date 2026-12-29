#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

spec fn mag(a: int) -> int { if a < 0 { -a } else { a } }

spec fn trunc_q(a: int, b: int) -> int {
    let q = mag(a) / mag(b);
    if (a < 0) != (b < 0) { -q } else { q }
}

spec fn trunc_r(a: int, b: int) -> int {
    let r = mag(a) % mag(b);
    if a < 0 { -r } else { r }
}

proof fn unsigned(a: int, b: int)
    requires a >= 0, b > 0,
    ensures a == b * (a / b) + a % b,
            0 <= a % b < b,
            0 <= a / b <= a,
            a / b == a && a != 0 ==> b == 1,
{
    let q = a / b;
    let r = a % b;
    vstd::arithmetic::div_mod::lemma_fundamental_div_mod(a,b);
    assert(0 <= r < b);
    assert(0 <= q <= a && (q == a && a != 0 ==> b == 1)) by(nonlinear_arith)
        requires a == b*q + r, 0 <= r < b, b > 0, a >= 0;
}

// h = 2^(width-1). This also covers i1 and signed MIN % -1.
// Truncation toward zero is characterized by the decomposition, remainder
// magnitude and the dividend's sign. The full quotient fits precisely
// outside the guard used by both sdiv and srem.
proof fn signed(a: int, b: int, h: int)
    requires h >= 1, -h <= a < h, -h <= b < h, b != 0,
    ensures a == b * trunc_q(a,b) + trunc_r(a,b),
            mag(trunc_r(a,b)) < mag(b),
            trunc_r(a,b) != 0 ==> (trunc_r(a,b) < 0) == (a < 0),
            -h <= trunc_r(a,b) < h,
            (-h <= trunc_q(a,b) < h) == !(a == -h && b == -1),
{
    unsigned(mag(a),mag(b));
    let q = mag(a) / mag(b);
    let r = mag(a) % mag(b);
    if a == -h && b == -1 {
        assert(h / 1 == h);
    }
    if a < 0 {
        if b < 0 {
            assert((-b)*q == -(b*q)) by(nonlinear_arith);
        } else {
            assert(b*(-q) == -(b*q)) by(nonlinear_arith);
        }
    } else if b < 0 {
        assert((-b)*q == b*(-q)) by(nonlinear_arith);
    }
}

// The scalar emitter replaces a checked operation with native signed
// arithmetic only for a positive compile-time denominator.
proof fn positive_divisor(a: int, b: int, h: int)
    requires 1 <= h <= 9223372036854775808,
             -h <= a < h, 0 < b < h,
    ensures -h <= trunc_q(a,b) < h, -h <= trunc_r(a,b) < h,
            !(a == -9223372036854775808int && b == -1),
{
    signed(a,b,h);
}

// For a successful conversion, the truncated integral value fits the
// declared range. Its i64/u64 carrier is narrowed by masking. The unsigned
// output is the residue and the signed residue decodes to the input.
proof fn cast_residue(n: int, half: int, signed: bool)
    requires half >= 1,
        signed ==> -half <= n < half,
        !signed ==> 0 <= n < 2*half,
    ensures ({
        let r = n % (2*half);
        0 <= r < 2*half &&
        (if signed && r >= half { r - 2*half } else { r }) == n
    }),
{
    let m = 2*half;
    if n >= 0 {
        vstd::arithmetic::div_mod::lemma_small_mod(n as nat,m as nat);
    } else {
        assert(0 <= n+m < m);
        vstd::arithmetic::div_mod::lemma_small_mod((n+m) as nat,m as nat);
        vstd::arithmetic::div_mod::lemma_mod_add_multiples_vanish(n,m);
    }
}

}
fn main() {}
