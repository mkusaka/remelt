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
    let offset = i64::from(ptr as u32) + 4 * i64::from(index);
    let result = gep(ptr, 4, 32, index as u64);
    if (0..=i64::from(u32::MAX)).contains(&offset) {
        let address = result.unwrap();
        assert_eq!(address >> 32, ptr >> 32);
        assert_eq!(i64::from(address as u32), offset);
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
