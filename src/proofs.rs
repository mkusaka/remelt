//! Kani checks against the same functions copied into generated programs.
use crate::runtime::{bin, cast, gep, mask, signed};

#[kani::proof]
fn mask_matches_power_of_two() {
    let width: u32 = kani::any();
    kani::assume((1..=64).contains(&width));
    assert_eq!(u128::from(mask(width)), (1u128 << width) - 1);
}

#[kani::proof]
fn sign_extension_matches_twos_complement() {
    let width: u32 = kani::any();
    kani::assume((1..=64).contains(&width));
    let bits: u64 = kani::any();
    let modulus = 1i128 << width;
    let raw = i128::from(bits) & (modulus - 1);
    let expected = if raw >= modulus / 2 {
        raw - modulus
    } else {
        raw
    };
    assert_eq!(i128::from(signed(bits, width)), expected);
}

#[kani::proof]
#[kani::unwind(10)]
fn integer_extensions_preserve_the_low_byte() {
    let x: u8 = kani::any();
    let wide = cast("sext", 8, u64::from(x), 64).unwrap();
    assert_eq!(wide, x as i8 as i64 as u64);
    assert_eq!(cast("trunc", 64, wide, 8), Ok(u64::from(x)));
    assert_eq!(cast("zext", 8, wide, 64), Ok(u64::from(x)));
}

#[kani::proof]
#[kani::unwind(10)]
fn byte_arithmetic_wraps() {
    let a: u8 = kani::any();
    let b: u8 = kani::any();
    let op = |name| bin(name, 8, u64::from(a), u64::from(b));
    assert_eq!(op("add"), Ok(u64::from(a.wrapping_add(b))));
    assert_eq!(op("sub"), Ok(u64::from(a.wrapping_sub(b))));
    assert_eq!(op("mul"), Ok(u64::from(a.wrapping_mul(b))));
}

#[kani::proof]
fn word_offset_cannot_change_allocation() {
    let ptr: u64 = kani::any();
    let index: i32 = kani::any();
    let offset = i64::from(ptr as i32) + 4 * i64::from(index);
    let result = gep(ptr, 4, 32, index as u64);
    if (i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&offset) {
        let address = result.unwrap();
        assert_eq!(address >> 32, ptr >> 32);
        assert_eq!(i64::from(address as i32), offset);
    } else {
        assert!(result.is_err());
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn fuel_charges_are_atomic_and_exact() {
    let budget: u64 = kani::any();
    let cost: u64 = kani::any();
    let mut m = crate::runtime::Machine::new(budget);
    assert_eq!(m.charge(cost).is_ok(), cost <= budget);
    let left = if cost <= budget {
        budget - cost
    } else {
        budget
    };
    assert!(m.charge(left).is_ok());
    assert!(m.charge(1).is_err());
    assert!(m.charge(0).is_ok());
}

#[kani::proof]
#[kani::unwind(12)]
fn unary_byte_operations_respect_width() {
    let input: u64 = kani::any();
    let x = input as u8;
    let op = |name| crate::runtime::unary(name, 8, input);
    assert_eq!(op("abs"), Ok(u64::from((x as i8).unsigned_abs())));
    assert_eq!(op("ctpop"), Ok(u64::from(x.count_ones())));
    assert_eq!(op("ctlz"), Ok(u64::from(x.leading_zeros())));
    assert_eq!(op("cttz"), Ok(u64::from(x.trailing_zeros())));
    assert_eq!(op("bitreverse"), Ok(u64::from(x.reverse_bits())));
}

#[kani::proof]
#[kani::unwind(10)]
fn byte_shifts_reject_oversized_counts() {
    let x: u8 = kani::any();
    let n: u8 = kani::any();
    let op = |name| bin(name, 8, x.into(), n.into()).ok();
    assert_eq!(op("shl"), x.checked_shl(n.into()).map(u64::from));
    assert_eq!(op("lshr"), x.checked_shr(n.into()).map(u64::from));
    assert_eq!(
        op("ashr"),
        (x as i8).checked_shr(n.into()).map(|v| u64::from(v as u8))
    );
}

#[kani::proof]
#[kani::unwind(16)]
fn pointer_tokens_round_trip_and_order() {
    let a: u64 = kani::any();
    let b: u64 = kani::any();
    let bits = cast("ptrtoint", 64, a, 64).unwrap();
    assert_eq!(bits, a);
    assert_eq!(cast("inttoptr", 64, bits, 64), Ok(a));
    let ordered = crate::runtime::cmp("pult", 64, a, b);
    if a / (1u64 << 32) == b / (1u64 << 32) {
        assert_eq!(ordered, Ok(u64::from((a as u32) < (b as u32))));
    } else {
        assert!(ordered.is_err());
    }
    assert_eq!(crate::runtime::cmp("peq", 64, a, b), Ok(u64::from(a == b)));
}

// Reference values use a widened modulus, independent of runtime::mask.
fn operands() -> (u32, u64, u64, u64) {
    let w: u32 = kani::any();
    kani::assume((1..=64).contains(&w));
    (w, kani::any(), kani::any(), ((1u128 << w) - 1) as u64)
}

#[kani::proof]
#[kani::unwind(12)]
fn division_matches_checked_bytes() {
    let a: u8 = kani::any();
    let b: u8 = kani::any();
    let op = |name| bin(name, 8, a.into(), b.into()).ok();
    assert_eq!(op("udiv"), a.checked_div(b).map(u64::from));
    assert_eq!(op("urem"), a.checked_rem(b).map(u64::from));
    let (x, y) = (a as i8, b as i8);
    let bits = |v: i8| u64::from(v as u8);
    assert_eq!(op("sdiv"), x.checked_div(y).map(bits));
    assert_eq!(op("srem"), x.checked_rem(y).map(bits));
}

#[kani::proof]
#[kani::unwind(12)]
fn division_traps_at_every_width() {
    let (w, a, _, m) = operands();
    let min = 1u64 << (w - 1);
    assert!(bin("udiv", w, a, 0).is_err());
    assert!(bin("urem", w, a, 0).is_err());
    assert!(bin("sdiv", w, a, 0).is_err());
    assert!(bin("srem", w, a, 0).is_err());
    assert!(bin("sdiv", w, min, m).is_err());
    assert!(bin("srem", w, min, m).is_err());
}

#[kani::proof]
#[kani::unwind(12)]
fn integer_comparisons_use_declared_sign_bit() {
    let (w, a, b, m) = operands();
    let op = |name| crate::runtime::cmp(name, w, a, b).unwrap();
    let (x, y) = (a & m, b & m);
    let sign = 1u64 << (w - 1);
    let (sx, sy) = (x ^ sign, y ^ sign);
    assert_eq!(op("eq"), u64::from(x == y));
    assert_eq!(op("ne"), u64::from(x != y));
    assert_eq!(op("ult"), u64::from(x < y));
    assert_eq!(op("ule"), u64::from(x <= y));
    assert_eq!(op("ugt"), u64::from(x > y));
    assert_eq!(op("uge"), u64::from(x >= y));
    assert_eq!(op("slt"), u64::from(sx < sy));
    assert_eq!(op("sle"), u64::from(sx <= sy));
    assert_eq!(op("sgt"), u64::from(sx > sy));
    assert_eq!(op("sge"), u64::from(sx >= sy));
}

#[kani::proof]
#[kani::unwind(12)]
fn logical_operations_and_extrema() {
    let (w, a, b, m) = operands();
    let op = |name| bin(name, w, a, b).unwrap();
    let (x, y) = (a & m, b & m);
    let sign = 1u64 << (w - 1);
    let less = (x ^ sign) < (y ^ sign);
    assert_eq!(op("smin"), if less { x } else { y });
    assert_eq!(op("smax"), if less { y } else { x });
    assert_eq!(op("umin"), if x < y { x } else { y });
    assert_eq!(op("umax"), if x < y { y } else { x });
    assert_eq!(op("and"), (a & b) & m);
    assert_eq!(op("or"), (a | b) & m);
    assert_eq!(op("xor"), (a ^ b) & m);
}

#[kani::proof]
#[kani::unwind(12)]
fn modular_and_saturating_sums() {
    let (w, a, b, m) = operands();
    let op = |name| bin(name, w, a, b).unwrap();
    let (x, y, cap) = (u128::from(a & m), u128::from(b & m), u128::from(m));
    assert_eq!(op("add"), ((x + y) & cap) as u64);
    assert_eq!(op("sub"), ((x + cap + 1 - y) & cap) as u64);
    assert_eq!(op("uadd.sat"), (x + y).min(cap) as u64);
    assert_eq!(op("usub.sat"), if x < y { 0 } else { (x - y) as u64 });
}

#[kani::proof]
#[kani::unwind(12)]
fn bitcasts_and_float_signs_preserve_payloads() {
    let a: u64 = kani::any();
    let w: u32 = kani::any();
    let out: u32 = kani::any();
    let bits = cast("bitcast", w, a, out);
    if w == out && (1..=64).contains(&w) {
        assert_eq!(bits, Ok(a & ((1u128 << w) - 1) as u64));
    } else {
        assert!(bits.is_err());
    }
    let neg = |width| crate::runtime::unary("fneg", width, a);
    assert_eq!(neg(32), Ok(u64::from(a as u32 ^ 0x8000_0000)));
    assert_eq!(neg(64), Ok(a ^ 0x8000_0000_0000_0000));
}

#[kani::proof]
#[kani::unwind(16)]
fn pointer_ordering_and_width_guards() {
    let a: u64 = kani::any();
    let b: u64 = kani::any();
    let w: u32 = kani::any();
    let out: u32 = kani::any();
    let expected = (w == 64 && out == 64).then_some(a);
    assert_eq!(cast("ptrtoint", w, a, out).ok(), expected);
    assert_eq!(cast("inttoptr", w, a, out).ok(), expected);
    let op = |name| crate::runtime::cmp(name, w, a, b).ok();
    let same = w == 64 && (a ^ b) <= u64::from(u32::MAX);
    let (x, y) = (a as u32, b as u32);
    assert_eq!(op("pne"), (w == 64).then_some(u64::from(a != b)));
    assert_eq!(op("pule"), same.then_some(u64::from(x <= y)));
    assert_eq!(op("pugt"), same.then_some(u64::from(x > y)));
    assert_eq!(op("puge"), same.then_some(u64::from(x >= y)));
}

#[kani::proof]
#[kani::unwind(12)]
fn integer_casts_across_all_widths() {
    let (w, a, _, m) = operands();
    let out: u32 = kani::any();
    kani::assume((1..=64).contains(&out));
    let dest = ((1u128 << out) - 1) as u64;
    let narrow = a & m;
    if out < w {
        assert_eq!(cast("trunc", w, a, out), Ok(a & dest));
    } else if out > w {
        let sign = 1u64 << (w - 1);
        let high = if narrow & sign != 0 { dest ^ m } else { 0 };
        assert_eq!(cast("zext", w, a, out), Ok(narrow));
        assert_eq!(cast("sext", w, a, out), Ok(narrow | high));
    }
}

#[kani::proof]
#[kani::unwind(12)]
fn wide_products_are_modular() {
    let a: u64 = kani::any();
    let b: u64 = kani::any();
    let product = u128::from(a) * u128::from(b);
    assert_eq!(bin("mul", 16, a, b), Ok(u64::from(product as u16)));
    assert_eq!(bin("mul", 32, a, b), Ok(u64::from(product as u32)));
    assert_eq!(bin("mul", 64, a, b), Ok(product as u64));
}

#[kani::proof]
#[kani::unwind(12)]
fn shifts_use_the_masked_count() {
    let (w, a, b, m) = operands();
    let op = |name| bin(name, w, a, b);
    let (x, n) = (a & m, b & m);
    if n >= u64::from(w) {
        assert!(op("shl").is_err());
        assert!(op("lshr").is_err());
        assert!(op("ashr").is_err());
    } else {
        let neg = x & (1u64 << (w - 1)) != 0;
        let fill = if neg { m ^ (m >> n) } else { 0 };
        assert_eq!(op("shl"), Ok((a << n) & m));
        assert_eq!(op("lshr"), Ok(x >> n));
        assert_eq!(op("ashr"), Ok((x >> n) | fill));
    }
}

#[kani::proof]
#[kani::unwind(12)]
fn checked_abs_and_byte_swaps() {
    let (w, a, _, m) = operands();
    let x = a & m;
    let min = 1u64 << (w - 1);
    let magnitude = if x < min { x } else { x.wrapping_neg() & m };
    let abs = crate::runtime::unary("c_abs", w, a);
    assert_eq!(abs.ok(), (x != min).then_some(magnitude));
    let swap = |width| crate::runtime::unary("bswap", width, a);
    assert_eq!(swap(16), Ok(u64::from((a as u16).swap_bytes())));
    assert_eq!(swap(32), Ok(u64::from((a as u32).swap_bytes())));
    let [p, q, r, s, t, u, _, _] = a.to_le_bytes();
    assert_eq!(swap(48), Ok(u64::from_be_bytes([0, 0, p, q, r, s, t, u])));
    assert_eq!(swap(64), Ok(a.swap_bytes()));
    if !matches!(w, 16 | 32 | 48 | 64) {
        assert!(swap(w).is_err());
    }
}

#[kani::proof]
fn wide_gep_offsets_are_checked() {
    let ptr: u64 = kani::any();
    let index: i64 = kani::any();
    let byte_offset = i128::from(ptr as i32) + i128::from(index);
    let byte = gep(ptr, 1, 64, index as u64);
    if let Ok(expected) = i32::try_from(byte_offset) {
        let value = byte.unwrap();
        assert_eq!(value >> 32, ptr >> 32);
        assert_eq!(value as i32, expected);
    } else {
        assert!(byte.is_err());
    }
    let offset = i128::from(ptr as i32) + 8 * i128::from(index);
    let address = gep(ptr, 8, 64, index as u64);
    if (i128::from(i32::MIN)..=i128::from(i32::MAX)).contains(&offset) {
        let value = address.unwrap();
        assert_eq!(value >> 32, ptr >> 32);
        assert_eq!(i128::from(value as i32), offset);
    } else {
        assert!(address.is_err());
    }
}

#[kani::proof]
#[kani::unwind(14)]
fn bit_counts_and_reversal_at_every_width() {
    let (w, a, _, m) = operands();
    let x = a & m;
    let unary = |name, word| crate::runtime::unary(name, w, word).unwrap();
    let pop = unary("ctpop", a);
    let lz = unary("ctlz", a);
    let tz = unary("cttz", a);
    let reverse = unary("bitreverse", a);
    let width = u64::from(w);
    assert!(pop <= width && lz <= width && tz <= width);
    if x == 0 {
        assert_eq!((pop, lz, tz), (0, width, width));
    } else {
        // This recurrence and the zero base characterize the population count.
        assert_eq!(pop, (x & 1) + unary("ctpop", x >> 1));
        assert!(lz < width && tz < width);
        assert_eq!(x >> (width - 1 - lz), 1);
        let low = 1u64 << tz;
        assert_eq!(x & (low - 1), 0);
        assert_eq!(x & low, low);
    }
    let i: u32 = kani::any();
    kani::assume(i < w);
    assert_eq!(reverse & !m, 0);
    assert_eq!((reverse >> i) & 1, (x >> (w - 1 - i)) & 1);
}
