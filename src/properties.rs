use crate::runtime::{Machine, bin, cast, cmp, gep, mask, signed};
#[test]
fn all_byte_pairs_match_rust_integer_operations() {
    for x in u8::MIN..=u8::MAX {
        let a = u64::from(x);
        for y in u8::MIN..=u8::MAX {
            let b = u64::from(y);
            let (i, j) = (x as i8, y as i8);
            for (op, expected) in [
                ("add", x.wrapping_add(y)),
                ("sub", x.wrapping_sub(y)),
                ("mul", x.wrapping_mul(y)),
                ("and", x & y),
                ("or", x | y),
                ("xor", x ^ y),
                ("smin", i.min(j) as u8),
                ("smax", i.max(j) as u8),
                ("umin", x.min(y)),
                ("umax", x.max(y)),
            ] {
                assert_eq!(bin(op, 8, a, b), Ok(u64::from(expected)), "{x} {op} {y}");
            }
            for (op, expected) in [
                ("udiv", x.checked_div(y)),
                ("urem", x.checked_rem(y)),
                ("sdiv", i.checked_div(j).map(|v| v as u8)),
                ("srem", i.checked_rem(j).map(|v| v as u8)),
                ("shl", x.checked_shl(y.into())),
                ("lshr", x.checked_shr(y.into())),
                ("ashr", i.checked_shr(y.into()).map(|v| v as u8)),
            ] {
                assert_eq!(
                    bin(op, 8, a, b).ok(),
                    expected.map(u64::from),
                    "{x} {op} {y}"
                );
            }
            for (op, expected) in [
                ("eq", x == y),
                ("ne", x != y),
                ("ult", x < y),
                ("ule", x <= y),
                ("ugt", x > y),
                ("uge", x >= y),
                ("slt", i < j),
                ("sle", i <= j),
                ("sgt", i > j),
                ("sge", i >= j),
            ] {
                assert_eq!(cmp(op, 8, a, b), Ok(u64::from(expected)), "{x} {op} {y}");
            }
        }
    }
}

#[test]
fn boundary_values_round_trip_through_every_width() {
    for w in 1..=64 {
        let modulus = 1i128 << w;
        assert_eq!(i128::from(mask(w)), modulus - 1);
        for raw in [0, 1, modulus / 2 - 1, modulus / 2, modulus - 1] {
            let v = raw as u64;
            let expected = if raw < modulus / 2 {
                raw
            } else {
                raw - modulus
            };
            assert_eq!(i128::from(signed(v, w)), expected);
            if w < 64 {
                let extended = cast("sext", w, v, 64).unwrap();
                assert_eq!(extended, expected as u64);
                assert_eq!(cast("trunc", 64, extended, w), Ok(v));
                assert_eq!(cast("zext", w, v, 64), Ok(v));
            }
            let mut m = Machine::new(0);
            let size = u64::from(w.div_ceil(8));
            let p = m.alloc(size).unwrap();
            assert!(m.load(p, w).is_err());
            assert!(m.store(p + 1, w, v).is_err());
            m.store(p, w, v).unwrap();
            assert_eq!(m.load(p, w), Ok(v));
            for offset in 0..size {
                assert_eq!(m.load(p + offset, 8), Ok((v >> (8 * offset)) & 255));
            }
        }
    }
}

#[test]
fn frame_restore_never_revives_a_pointer() {
    let mut m = Machine::new(5);
    let p = m.alloc(8).unwrap();
    let mark = m.mark();
    let child = m.alloc(8).unwrap();
    m.store(child, 32, 42).unwrap();
    let tail = gep(p, 4, 32, 1).unwrap();
    m.store(tail, 32, 99).unwrap();
    assert_eq!(gep(tail, 4, 32, u64::from(u32::MAX)), Ok(p));
    assert!(gep(p, 4, 32, u64::from(u32::MAX)).is_err());
    assert!(gep(p, 4, 32, 1 << 30).is_err());
    m.restore(mark);
    assert_ne!(m.alloc(8).unwrap(), child);
    assert!(m.load(child, 32).is_err());
    assert_eq!(m.load(tail, 32), Ok(99));
    assert!(m.alloc(u64::MAX).is_err());
    assert!(m.charge(6).is_err());
    assert!(m.charge(5).is_ok());
    assert!(m.charge(1).is_err());
}

#[test]
fn memory_moves_match_snapshot_for_all_small_ranges() {
    let data = [17, 32, 41, 63, 89, 90, 98, 156];
    for len in 0..=data.len() {
        for src in 0..=data.len() - len {
            for dst in 0..=data.len() - len {
                for is_move in [false, true] {
                    let mut m = Machine::new(len as u64);
                    let p = m.alloc(8).unwrap();
                    m.store(p, 64, u64::from_le_bytes(data)).unwrap();
                    let actual = m.copy(p + dst as u64, p + src as u64, len as u64, is_move);
                    let mut expected = data;
                    if is_move || src == dst || src.abs_diff(dst) >= len {
                        actual.unwrap();
                        expected[dst..dst + len].copy_from_slice(&data[src..src + len]);
                    } else {
                        assert!(actual.is_err());
                    }
                    assert_eq!(m.load(p, 64), Ok(u64::from_le_bytes(expected)));
                }
            }
        }
    }
}

#[test]
fn copy_preserves_initialization_and_charges_per_byte() {
    let mut m = Machine::new(11);
    let p = m.alloc(4).unwrap();
    let q = m.alloc(4).unwrap();
    m.copy(0, 0, 0, false).unwrap();
    m.fill(0, 0, 0).unwrap();
    m.fill(p, 0x1ab, 3).unwrap();
    m.copy(q, p, 4, false).unwrap();
    assert_eq!(m.load(q, 24), Ok(0xababab));
    assert!(m.load(q, 32).is_err());
    m.store(q, 32, 42).unwrap();
    m.copy(p, q, 4, false).unwrap();
    assert_eq!(m.load(p, 32), Ok(42));
    assert!(m.fill(q, 0, 1).is_err());
    assert!(m.copy(p, q, 1, false).is_err());
}

#[test]
fn unary_intrinsics_match_byte_and_word_operations() {
    for byte in u8::MIN..=u8::MAX {
        let op = |name| crate::runtime::unary(name, 8, byte.into());
        assert_eq!(op("abs"), Ok(u64::from((byte as i8).unsigned_abs())));
        assert_eq!(
            op("c_abs").ok(),
            (byte as i8).checked_abs().map(|v| v as u64)
        );
        assert_eq!(op("ctlz"), Ok(u64::from(byte.leading_zeros())));
        assert_eq!(op("cttz"), Ok(u64::from(byte.trailing_zeros())));
        assert_eq!(op("ctpop"), Ok(u64::from(byte.count_ones())));
        assert_eq!(op("bitreverse"), Ok(u64::from(byte.reverse_bits())));
        assert!(op("bswap").is_err());
    }
    for word in u16::MIN..=u16::MAX {
        assert_eq!(
            crate::runtime::unary("bswap", 16, word.into()),
            Ok(u64::from(word.swap_bytes()))
        );
    }
}
