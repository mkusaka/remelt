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
                ("uadd.sat", x.saturating_add(y)),
                ("usub.sat", x.saturating_sub(y)),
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
    let before = gep(p, 4, 32, u64::from(u32::MAX)).unwrap();
    assert_eq!(before >> 32, p >> 32);
    assert_eq!(before as i32, -4);
    assert!(m.load(before, 8).is_err());
    assert!(m.store(before, 8, 1).is_err());
    assert_eq!(gep(before, 4, 32, 1), Ok(p));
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

#[test]
fn nested_frames_release_exactly_their_own_memory_budget() {
    // Exercise the published limits independently of the runtime constants.
    const BYTES: u64 = 16_777_216;
    let mut m = Machine::new(0);
    assert_eq!(m.mark(), 0);
    let base = m.alloc(BYTES - 8).unwrap();
    m.store(base + BYTES - 9, 8, 123).unwrap();
    let parent = m.mark();
    assert_eq!(parent, 1);
    assert!(m.alloc(9).is_err());
    assert_eq!(m.mark(), parent);
    let child = m.alloc(3).unwrap();
    let nested = m.mark();
    assert_eq!(nested, 2);
    let tail = m.alloc(5).unwrap();
    assert!(m.alloc(1).is_err());
    m.restore(nested);
    assert!(m.load(tail, 8).is_err());
    assert!(m.alloc(6).is_err());
    m.alloc(5).unwrap();
    m.restore(parent);
    assert!(m.load(child, 8).is_err());
    assert_eq!(m.load(base + BYTES - 9, 8), Ok(123));
    assert!(m.alloc(9).is_err());
    m.alloc(8).unwrap();
    assert!(m.alloc(1).is_err());
}

#[test]
fn empty_allocations_still_use_slots_until_restore() {
    let mut m = Machine::new(0);
    for _ in 0..65_536 {
        m.alloc(0).unwrap();
    }
    assert_eq!(m.mark(), 65_536);
    assert!(m.alloc(0).is_err());
    m.restore(65_535);
    m.alloc(1).unwrap();
    assert!(m.alloc(0).is_err());
    m.restore(0);
    assert_eq!(m.mark(), 0);
}

#[test]
fn invalid_bulk_ranges_leave_initialized_bytes_intact() {
    let mut m = Machine::new(32);
    let p = m.alloc(4).unwrap();
    let q = m.alloc(4).unwrap();
    m.store(p, 32, 0xaabbccdd).unwrap();
    m.store(q, 32, 0x12345678).unwrap();
    assert!(m.copy(q, p + 1, 4, false).is_err());
    assert!(m.copy(q + 1, p, 4, true).is_err());
    assert!(m.fill(q + 1, 0, 4).is_err());
    assert!(m.copy(p, 0, 1, false).is_err());
    assert_eq!(m.load(p, 32), Ok(0xaabbccdd));
    assert_eq!(m.load(q, 32), Ok(0x12345678));
    assert!(m.access(p + 1, usize::MAX).is_err());
    assert_eq!(m.access(p + 4, 0).unwrap().len(), 0);
    assert!(m.access(p + 5, 0).is_err());
}

#[test]
fn unsupported_numeric_forms_trap() {
    use crate::runtime::{fma, unary};
    assert!(bin("unknown", 32, 0, 1).is_err());
    assert!(cmp("unknown", 32, 0, 1).is_err());
    assert!(cmp("funknown", 32, 0, 1).is_err());
    assert!(cmp("foeq", 16, 0, 1).is_err());
    assert!(cast("uitofp", 1, 1, 16).is_err());
    assert!(cast("fptosi", 16, 0, 1).is_err());
    assert!(cast("fptoui", 32, 0, 65).is_err());
    assert!(cast("bitcast", 16, 1, 32).is_err());
    assert!(cast("fptrunc", 32, 1, 32).is_err());
    assert!(cast("fpext", 32, 1, 32).is_err());
    assert!(unary("ctpop", 0, 1).is_err());
    assert!(unary("abs", 65, 1).is_err());
    assert!(unary("fneg", 8, 1).is_err());
    assert!(fma(16, 1, 2, 3).is_err());
}

#[test]
fn integer_to_float_casts_use_the_declared_input_width() {
    for (raw, signed, unsigned) in [
        (0x0180, -128.0_f64, 128.0_f64),
        (0xff7f, 127.0, 127.0),
        (0x03ff, -1.0, 255.0),
    ] {
        for (op, expected) in [("sitofp", signed), ("uitofp", unsigned)] {
            assert_eq!(cast(op, 8, raw, 64), Ok(expected.to_bits()));
            assert_eq!(
                cast(op, 8, raw, 32),
                Ok(u64::from((expected as f32).to_bits()))
            );
        }
    }
    assert!(cast("uitofp", 0, 3, 32).is_err());
    assert!(cast("sitofp", 65, 3, 64).is_err());
}

#[test]
fn guest_tokens_and_bitcast_widths() {
    for w in 0..=65 {
        for out in 0..=65 {
            let same = w == out && (1..=64).contains(&w);
            let bits = cast("bitcast", w, u64::MAX, out);
            assert_eq!(bits.is_ok(), same);
            if same {
                assert_eq!(bits.unwrap(), mask(w));
            }
            for op in ["ptrtoint", "inttoptr", "ptrtoaddr"] {
                let token = 0x8000_0003_0000_00abu64;
                let result = cast(op, w, token, out);
                assert_eq!(result.is_ok(), w == 64 && out == 64);
                if let Ok(actual) = result {
                    assert_eq!(actual, token);
                }
            }
        }
    }
}

#[test]
fn address_index_requires_a_representable_offset() {
    for allocation in [0, 1, 0x8000_0001, u32::MAX] {
        let base = u64::from(allocation) << 32;
        for low in [0, 1, i32::MAX as u32, 1 << 31, u32::MAX] {
            let word = base | u64::from(low);
            let expected = if low > i32::MAX as u32 {
                Err("negative address offset")
            } else {
                Ok(word)
            };
            assert_eq!(cast("ptrtoaddr", 64, word, 64), expected);
            assert_eq!(cast("ptrtoint", 64, word, 64), Ok(word));
        }
    }
}

#[test]
fn ordered_pointer_comparisons_require_one_allocation() {
    for a in [0, 1, 65536, u32::MAX as u64] {
        for b in [0, 1, 65536, u32::MAX as u64] {
            let x = (1u64 << 32) | a;
            let y = (1u64 << 32) | b;
            for op in ["eq", "ne", "ult", "ule", "ugt", "uge"] {
                let pred = format!("p{op}");
                assert_eq!(cmp(&pred, 64, x, y), cmp(op, 64, a, b));
                let other = y + (1 << 32);
                match op {
                    "eq" => assert_eq!(cmp(&pred, 64, x, other), Ok(0)),
                    "ne" => assert_eq!(cmp(&pred, 64, x, other), Ok(1)),
                    _ => assert_eq!(
                        cmp(&pred, 64, x, other),
                        Err("unsupported guest pointer ordering")
                    ),
                }
                assert_eq!(cmp(&pred, 32, x, y), Err("invalid pointer width"));
                // Cross the sign boundary in both the offset and allocation.
                let tag = 0xffff_ffff_0000_0000;
                assert_eq!(cmp(&pred, 64, tag | a, tag | b), cmp(op, 64, a, b));
                assert_eq!(cmp(&pred, 64, a, b), cmp(op, 64, a, b));
            }
        }
    }
    assert!(cmp("pslt", 64, 0, 0).is_err());
}

#[test]
fn saturating_unsigned_extremes() {
    for w in 1..=64 {
        let max = mask(w);
        for (x, y) in [(max, max), (max, 1), (0, max), (max / 2, max / 2)] {
            let wide = u128::from(x) + u128::from(y);
            assert_eq!(
                bin("uadd.sat", w, x, y),
                Ok(wide.min(u128::from(max)) as u64)
            );
            assert_eq!(bin("usub.sat", w, x, y), Ok(x.saturating_sub(y)));
        }
    }
}

#[test]
fn signed_offsets_preserve_identity_and_reject_wraparound() {
    for id in [1u64, 2, u64::from(u32::MAX)] {
        let base = id << 32;
        for edge in [i64::from(i32::MIN), i64::from(i32::MAX)] {
            let before = gep(base, 1, 64, edge as u64).unwrap();
            assert_eq!(before >> 32, id);
            assert_eq!(i64::from(before as i32), edge);
            assert_eq!(gep(before, 1, 64, (-edge) as u64), Ok(base));
            assert!(gep(before, 1, 64, edge.signum() as u64).is_err());
            assert!(gep(base, 1, 64, (edge + edge.signum()) as u64).is_err());
        }
    }
}

#[test]
fn unaligned_word_paths_preserve_byte_order_and_error_priority() {
    for width in 1..=64u32 {
        let n = width.div_ceil(8) as usize;
        let mut m = Machine::new(10_000);
        let p = m.alloc((n + 2) as u64).unwrap();
        let value = 0x9ac3_8d17_004f_82ff;
        let expected = value & mask(width);
        m.store(p, 8, 0xab).unwrap();
        assert_eq!(m.load(p + 3, width), Err("out of bounds"));
        assert_eq!(m.store(p + 3, width, value), Err("out of bounds"));
        for i in 1..=n {
            assert_eq!(m.load(p + i as u64, 8), Err("uninitialized byte"));
        }
        m.store(p + 1 + n as u64, 8, 0xcd).unwrap();
        m.store(p + 1, width, value).unwrap();
        assert_eq!(m.load(p + 1, width), Ok(expected));
        assert_eq!(m.load(p, 8), Ok(0xab));
        assert_eq!(m.load(p + 1 + n as u64, 8), Ok(0xcd));
        for i in 0..n {
            assert_eq!(m.load(p + 1 + i as u64, 8), Ok((expected >> (8 * i)) & 255));
            m.access(p + 1, n).unwrap()[i] = None;
            assert_eq!(m.load(p + 1, width), Err("uninitialized byte"));
            m.store(p + 1, width, value).unwrap();
        }
    }
}

#[test]
fn buffer_initialization_matches_alloc_then_store() {
    for size in [0, 1, 2, 7, 8, 15, 16, 127, 128, 255, 256, 4097] {
        let mut direct = Machine::new(8000);
        let mut reference = Machine::new(8000);
        let mut source: Vec<u8> = (0..size).map(|i| (i * 137) as u8).collect();
        assert_eq!(direct.alloc(2), reference.alloc(2));
        let start = direct.mark();
        let p = direct.alloc_buffer(&source).unwrap();
        assert_eq!(reference.alloc(size as u64), Ok(p));
        for (i, &b) in source.iter().enumerate() {
            reference.store(p + i as u64, 8, b as u64).unwrap();
        }
        source.fill(0);
        assert_eq!(direct.access(p, size), reference.access(p, size));
        assert_eq!(direct.mark(), reference.mark());
        assert_eq!(direct.charge(8000), Ok(()));
        assert_eq!(direct.charge(1), Err("out of fuel"));
        direct.restore(start);
        reference.restore(start);
        assert!(direct.access(p, 0).is_err());
        assert_eq!(direct.alloc(1), reference.alloc(1));
    }
}

#[test]
fn high_products_round_toward_negative_infinity() {
    for op in ["smulh", "umulh"] {
        for width in [0, 65, 128] {
            assert!(bin(op, width, 1, 1).is_err());
        }
        for width in 1..=64 {
            let top = 1u64 << (width - 1);
            let m = mask(width);
            let values = [0, 1, top - 1, top, top + 1, m - 1, m, u64::MAX];
            for a in values {
                for b in values {
                    let signed = |v: u64| i128::from((v & m) ^ top) - i128::from(top);
                    let expected = if op == "smulh" {
                        (signed(a) * signed(b)).div_euclid(1i128 << width) as u64 & m
                    } else {
                        ((u128::from(a & m) * u128::from(b & m)) / (1u128 << width)) as u64
                    };
                    assert_eq!(bin(op, width, a, b), Ok(expected), "{op} i{width} {a} {b}");
                }
            }
        }
    }
}
