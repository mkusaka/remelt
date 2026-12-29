#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

spec fn divisor(b: int) -> int { if b > 0 { b } else { 1 } }
spec fn magnitude(a: int) -> int { if a < 0 { -a } else { a } }

proof fn quotient(a: int, b: int, limit: int)
    requires a >= 0, b > 0, limit >= 0,
    ensures (a > limit / b) == (a * b > limit),
{
    let q = limit / b;
    let r = limit % b;
    vstd::arithmetic::div_mod::lemma_fundamental_div_mod(limit, b);
    assert(q * b == b * q) by(nonlinear_arith);
    assert(limit == q * b + r);
    assert(0 <= r < b);
    assert((a > q) == (a * b > limit)) by(nonlinear_arith)
        requires limit == q * b + r, 0 <= r < b;
}

proof fn mul_flag(a: int, b: int, limit: int)
    requires a >= 0, b >= 0, limit >= 0, b == 0 ==> a <= limit,
    ensures
        divisor(b) >= 1,
        (a > limit / divisor(b)) == (a * b > limit),
{
    if b == 0 {
        assert(limit / 1 == limit);
    } else {
        quotient(a, b, limit);
    }
}

proof fn unsigned_mul(a: int, b: int, max: int)
    requires max >= 1, 0 <= a <= max, 0 <= b <= max,
    ensures
        1 <= divisor(b) <= max,
        (a > max / divisor(b)) == (a * b > max),
{
    mul_flag(a, b, max);
}

spec fn allowance(a: int, b: int, high: int) -> int {
    if (a < 0) != (b < 0) { high } else { high - 1 }
}

proof fn signed_mul(a: int, b: int, high: int)
    requires high >= 1, -high <= a < high, -high <= b < high,
    ensures
        0 <= magnitude(a) <= high,
        1 <= divisor(magnitude(b)) <= high,
        (magnitude(a) > allowance(a, b, high) / divisor(magnitude(b))) ==
            (a * b < -high || a * b >= high),
{
    let x = magnitude(a);
    let y = magnitude(b);
    let bound = allowance(a, b, high);
    mul_flag(x, y, bound);
    assert(x * y >= 0) by(nonlinear_arith) requires x >= 0, y >= 0;
    if a < 0 {
        if b < 0 {
            assert((-a) * (-b) == a * b) by(nonlinear_arith);
        } else {
            assert((-a) * b == -(a * b)) by(nonlinear_arith);
        }
    } else if b < 0 {
        assert(a * (-b) == -(a * b)) by(nonlinear_arith);
    }
}

// Bit k is the sign bit for width k+1. Other bits may be arbitrary.
proof fn xor_signs(a: u64, b: u64, r: u64, k: u64)
    requires k < 64,
    ensures ({
        let mask = 1u64 << k;
        let sa = a & mask != 0;
        let sb = b & mask != 0;
        let sr = r & mask != 0;
        &&& ((a ^ b) & mask != 0) == (sa != sb)
        &&& ((a ^ r) & (b ^ r) & mask != 0) == ((sa != sr) && (sb != sr))
        &&& ((a ^ r) & (b ^ a) & mask != 0) == ((sa != sr) && (sb != sa))
    }),
{
    assert(((a ^ b) & (1u64 << k) != 0) ==
        ((a & (1u64 << k) != 0) != (b & (1u64 << k) != 0))) by(bit_vector);
    assert(((a ^ r) & (b ^ r) & (1u64 << k) != 0) ==
        (((a ^ r) & (1u64 << k) != 0) && ((b ^ r) & (1u64 << k) != 0))) by(bit_vector);
    assert(((a ^ r) & (b ^ a) & (1u64 << k) != 0) ==
        (((a ^ r) & (1u64 << k) != 0) && ((b ^ a) & (1u64 << k) != 0))) by(bit_vector);
    assert(((a ^ r) & (1u64 << k) != 0) ==
        ((a & (1u64 << k) != 0) != (r & (1u64 << k) != 0))) by(bit_vector);
    assert(((b ^ r) & (1u64 << k) != 0) ==
        ((b & (1u64 << k) != 0) != (r & (1u64 << k) != 0))) by(bit_vector);
    assert(((b ^ a) & (1u64 << k) != 0) ==
        ((b & (1u64 << k) != 0) != (a & (1u64 << k) != 0))) by(bit_vector);
}

spec fn wrap(z: int, lo: int, hi: int) -> int {
    if z < lo { z + (hi - lo) }
    else if z >= hi { z - (hi - lo) }
    else { z }
}

proof fn signed_add_sub(a: int, b: int, h: int)
    requires h >= 1, -h <= a < h, -h <= b < h,
    ensures ({
        let add = wrap(a + b, -h, h);
        let sub = wrap(a - b, -h, h);
        &&& -h <= add < h
        &&& -h <= sub < h
        &&& (((a < 0) != (add < 0)) && ((b < 0) != (add < 0))) ==
            (a + b < -h || a + b >= h)
        &&& (((a < 0) != (sub < 0)) && ((b < 0) != (a < 0))) ==
            (a - b < -h || a - b >= h)
    }),
{}

proof fn unsigned_add_sub(a: int, b: int, modulus: int)
    requires modulus >= 2, 0 <= a < modulus, 0 <= b < modulus,
    ensures ({
        let add = wrap(a + b, 0, modulus);
        let sub = wrap(a - b, 0, modulus);
        &&& 0 <= add < modulus
        &&& 0 <= sub < modulus
        &&& (add < a) == (a + b >= modulus)
        &&& (a < b) == (a - b < 0)
    }),
{}

}
fn main() {}
