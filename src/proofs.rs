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
