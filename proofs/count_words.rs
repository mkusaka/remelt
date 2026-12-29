#![forbid(unsafe_code)]
use vstd::prelude::*;
use vstd::bits::*;
use vstd::arithmetic::power2::*;
use vstd::arithmetic::div_mod::*;

verus! {

// On the validated interval 1..=64, mask uses a shift in 0..=63.
fn word_mask(w:u32) -> (v:u64)
    requires 1 <= w <= 64,
    ensures v == low_bits_mask(w as nat), v == pow2(w as nat)-1,
{
    let shift = 64u32-w;
    let v = u64::MAX.checked_shr(64u32.saturating_sub(w)).unwrap_or(0);
    proof {
        lemma_unsigned_int_max_is_pow2_minus_1();
        lemma_pow2_pos(w as nat);
        lemma_pow2_pos(shift as nat);
        lemma_pow2_adds(w as nat, shift as nat);
        lemma_u64_shr_is_div(u64::MAX,shift as u64);
        let q = pow2(w as nat) as int;
        let d = pow2(shift as nat) as int;
        assert((q-1)*d + (d-1) == q*d-1) by(nonlinear_arith);
        lemma_fundamental_div_mod_converse(u64::MAX as int,d,q-1,d-1);
    }
    v
}

proof fn masked_word(x:u64,w:u32,mask:u64)
    requires 1 <= w <= 64, mask == low_bits_mask(w as nat),
    ensures (x & mask) == (x as int) % (pow2(w as nat) as int),
{
    lemma_unsigned_int_max_is_pow2_minus_1();
    if w == 64 {
        assert(x & u64::MAX == x) by(bit_vector);
        lemma_small_mod(x as nat,pow2(64));
    } else {
        lemma_u64_pow2_no_overflow(w as nat);
        lemma_pow2_pos(w as nat);
        lemma_u64_low_bits_mask_is_mod(x,w as nat);
    }
}

fn backedges(a:u64,z:u64,w:u32,post:u64) -> (b:u64)
    requires 1 <= w <= 64, post <= 1,
    ensures b == (z - a - post) % (pow2(w as nat) as int),
{
    let d = z.wrapping_sub(a);
    let t = d.wrapping_sub(post);
    let m = word_mask(w);
    proof {
        masked_word(t,w,m);
        lemma_unsigned_int_max_is_pow2_minus_1();
        lemma_pow2_pos(w as nat);
        lemma_pow2_adds(w as nat,(64-w) as nat);
        let full = pow2(64) as int;
        let small = pow2(w as nat) as int;
        let multiple = pow2((64-w) as nat) as int;
        assert(full == small*multiple);
        assert(d == z-a || d == z-a+full);
        assert(t == d-post || t == d-post+full);
        if t != z-a-post {
            if t == z-a-post+full {
                lemma_mod_multiples_vanish(multiple,z-a-post,small);
            } else {
                assert(small*(2*multiple) == 2*(small*multiple)) by(nonlinear_arith);
                lemma_mod_multiples_vanish(2*multiple,z-a-post,small);
            }
        }
    }
    t & m
}

fn strided(a:u64,z:u64,w:u32,shift:u32,post:u64) -> (r:Option<u64>)
    requires shift < w <= 64, post <= 1,
    ensures
        (r is Some) == ((a as int) % (pow2(shift as nat) as int)
                        == (z as int) % (pow2(shift as nat) as int)),
        r is Some ==> r->Some_0 ==
            (((z as int)/(pow2(shift as nat) as int)
            - (a as int)/(pow2(shift as nat) as int) - post)
            % (pow2((w-shift) as nat) as int)),
{
    if shift == 0 {
        proof { lemma2_to64(); }
        return Some(backedges(a,z,w,post));
    }
    let low = word_mask(shift);
    proof {
        masked_word(a,shift,low);
        masked_word(z,shift,low);
        assert(((a ^ z) & low == 0) == ((a & low) == (z & low))) by(bit_vector);
        lemma_u64_shr_is_div(a,shift as u64);
        lemma_u64_shr_is_div(z,shift as u64);
    }
    if (a ^ z) & low != 0 {
        return None;
    }
    Some(backedges(a >> shift,z >> shift,w-shift,post))
}
}
fn main() {}
