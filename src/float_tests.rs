//! Scalar floating-point semantics, including boundaries that saturating casts hide.
use crate::runtime::{bin, cast, cmp, unary};

fn bits(x: f32) -> u64 {
    u64::from(x.to_bits())
}

#[test]
fn arithmetic_respects_precision_and_signed_zero() {
    for (op, expected) in [
        ("fadd", -3.5_f64),
        ("fsub", -7.5),
        ("fmul", -11.0),
        ("fdiv", -2.75),
        ("frem", -1.5),
    ] {
        assert_eq!(
            bin(op, 32, bits(-5.5), bits(2.0)),
            Ok(bits(expected as f32))
        );
        assert_eq!(
            bin(op, 64, (-5.5f64).to_bits(), 2.0f64.to_bits()),
            Ok(expected.to_bits())
        );
    }
    assert_eq!(
        bin("fadd", 32, bits(16777216.0), bits(1.0)),
        Ok(bits(16777216.0))
    );
    assert_eq!(
        bin("fdiv", 32, bits(1.0), bits(-0.0)),
        Ok(bits(f32::NEG_INFINITY))
    );
    assert_eq!(
        bin("fmul", 64, 0, (-1.0f64).to_bits()),
        Ok((-0.0f64).to_bits())
    );
    assert!(f64::from_bits(bin("frem", 64, 1, 0).unwrap()).is_nan());
    assert!(bin("fdiv", 16, 1, 1).is_err());
}

#[test]
fn bit_operations_preserve_payloads() {
    for value in [
        0u64,
        1,
        0x7ff0_0000_0000_1234,
        0x7ff8_0000_0000_0001,
        u64::MAX,
    ] {
        assert_eq!(cast("bitcast", 64, value, 64), Ok(value));
        assert_eq!(unary("fneg", 64, value), Ok(value ^ (1 << 63)));
    }
    assert_eq!(unary("fneg", 32, 0x7f80_0001), Ok(0xff80_0001));
    assert!(cast("bitcast", 32, 1, 64).is_err());
}

#[test]
fn every_predicate_handles_less_equal_greater_and_unordered() {
    let values = [
        (-1.0, 0.0),
        (-0.0, 0.0),
        (1.0, 0.0),
        (f64::NAN, 0.0),
        (1.0, f64::NAN),
    ];
    // Mask bits from least significant: less, equal, greater, unordered.
    for (op, truth) in [
        ("ffalse", 0),
        ("foeq", 2),
        ("fogt", 4),
        ("foge", 6),
        ("folt", 1),
        ("fole", 3),
        ("fone", 5),
        ("ford", 7),
        ("funo", 8),
        ("fueq", 10),
        ("fugt", 12),
        ("fuge", 14),
        ("fult", 9),
        ("fule", 11),
        ("fune", 13),
        ("ftrue", 15u64),
    ] {
        for (i, (a, b)) in values.into_iter().enumerate() {
            let answer = (truth >> i.min(3)) & 1;
            assert_eq!(
                cmp(op, 64, a.to_bits(), b.to_bits()),
                Ok(answer),
                "{op} {i}"
            );
            assert_eq!(
                cmp(op, 32, bits(a as f32), bits(b as f32)),
                Ok(answer),
                "{op} {i}"
            );
        }
    }
}

#[test]
fn truncate_then_check_integer_bounds() {
    for (width, x, signed, unsigned) in [
        (1, -1.5, Some(1), None),
        (1, 1.0, None, Some(1)),
        (8, -128.75, Some(128), None),
        (8, 127.99, Some(127), Some(127)),
        (8, -0.95, Some(0), Some(0)),
        (8, 255.25, None, Some(255)),
        (8, 256.0, None, None),
        (64, f64::INFINITY, None, None),
        (64, f64::NEG_INFINITY, None, None),
        (64, f64::NAN, None, None),
        (64, (1u64 << 63) as f64, None, Some(1 << 63)),
        (64, i64::MIN as f64, Some(1 << 63), None),
        (64, u64::MAX as f64, None, None),
    ] {
        assert_eq!(cast("fptosi", 64, x.to_bits(), width).ok(), signed);
        assert_eq!(cast("fptoui", 64, x.to_bits(), width).ok(), unsigned);
    }
    let below_u64_limit = (u64::MAX as f64).to_bits() - 1;
    assert_eq!(cast("fptoui", 64, below_u64_limit, 64), Ok(u64::MAX - 2047));
    assert!(cast("fptoui", 32, bits(f32::NAN), 32).is_err());
}

#[test]
fn conversions_avoid_intermediate_rounding() {
    let n = (1u64 << 63) + (1u64 << 39) + 1;
    assert_ne!(n as f32, (n as f64) as f32);
    assert_eq!(cast("uitofp", 64, n, 32), Ok(bits(n as f32)));
    assert_eq!(cast("sitofp", 8, 0xff, 64), Ok((-1.0f64).to_bits()));
    assert_eq!(cast("fpext", 32, bits(-0.0), 64), Ok((-0.0f64).to_bits()));
    assert_eq!(
        cast("fptrunc", 64, f64::MAX.to_bits(), 32),
        Ok(bits(f32::INFINITY))
    );
    assert!(cast("fpext", 64, 0, 32).is_err());
}

#[test]
fn fused_multiply_add_rounds_only_once() {
    use crate::runtime::fma;
    let e = f32::EPSILON;
    let (a, b) = (1.0 + e, 1.0 - e);
    assert_eq!(a * b - 1.0, 0.0);
    assert_eq!(fma(32, bits(a), bits(b), bits(-1.0)), Ok(bits(-e * e)));
    let e = f64::EPSILON;
    let (a, b) = (1.0 + e, 1.0 - e);
    assert_eq!(a * b - 1.0, 0.0);
    assert_eq!(
        fma(64, a.to_bits(), b.to_bits(), (-1.0f64).to_bits()),
        Ok((-e * e).to_bits())
    );
    assert!(fma(16, 0, 0, 0).is_err());
    assert!(f64::from_bits(fma(64, 0, f64::INFINITY.to_bits(), 0).unwrap()).is_nan());
}

#[test]
fn rounding_ties_domains_and_signed_zero() {
    for (op, arg, expected) in [
        ("sqrt", 4.0f64, 2.0f64),
        ("floor", -1.25, -2.0),
        ("ceil", -0.25, -0.0),
        ("trunc", -1.75, -1.0),
        ("round", -2.5, -3.0),
        ("roundeven", -2.5, -2.0),
        ("roundeven", 3.5, 4.0),
    ] {
        assert_eq!(unary(op, 64, arg.to_bits()), Ok(expected.to_bits()));
        assert_eq!(
            unary(op, 32, bits(arg as f32) | (1u64 << 55)),
            Ok(bits(expected as f32))
        );
        assert!(unary(op, 16, 0).is_err());
        for x in [-0.0f64, 0.0, f64::INFINITY] {
            assert_eq!(unary(op, 64, x.to_bits()), Ok(x.to_bits()));
            assert_eq!(unary(op, 32, bits(x as f32)), Ok(bits(x as f32)));
        }
        assert!(f64::from_bits(unary(op, 64, f64::NAN.to_bits()).unwrap()).is_nan());
    }
    assert!(f64::from_bits(unary("sqrt", 64, (-1.0f64).to_bits()).unwrap()).is_nan());
    assert!(f32::from_bits(unary("sqrt", 32, bits(-1.0)).unwrap() as u32).is_nan());
}

#[test]
fn raw_classification_masks_distinguish_every_category() {
    let single = [
        0x7f800001, 0xffc00000, 0xff800000, 0x80800000, 0x807fffff, 0x80000000, 0, 1, 0x800000,
        0x7f800000,
    ];
    let double = [
        0x7ff0000000000001,
        0xfff8000000000000,
        0xfff0000000000000,
        0x8010000000000000,
        0x8000000000000001,
        0x8000000000000000,
        0,
        0xfffffffffffff,
        0x10000000000000,
        0x7ff0000000000000,
    ];
    for (width, values) in [(32, single), (64, double)] {
        for (i, value) in values.into_iter().enumerate() {
            for mask in 0..1024u64 {
                assert_eq!(cmp("is.fpclass", width, value, mask), Ok(mask >> i & 1));
            }
        }
    }
}

#[test]
fn full_word_product_matches_split_arithmetic() {
    assert!(bin("mulhi", 63, 1, 2).is_err());
    for a in [0u64, 1, u32::MAX as u64, 1 << 32, 1 << 63, u64::MAX] {
        for b in [0, 1, 2, 3, 1 << 32, u64::MAX] {
            let (x, y) = (a >> 32, a & 0xffffffff);
            let (u, v) = (b >> 32, b & 0xffffffff);
            let middle = ((y * v) >> 32) + ((x * v) & 0xffffffff) + ((y * u) & 0xffffffff);
            let high = x * u + ((x * v) >> 32) + ((y * u) >> 32) + (middle >> 32);
            assert_eq!(bin("mulhi", 64, a, b), Ok(high));
        }
    }
}

#[test]
fn decimal_conversion_uses_the_exact_end_pointer_and_fuel() {
    use crate::runtime::Machine;
    for (src, value, used) in [
        ("", 0.0f64, 0),
        ("  \t", 0.0, 0),
        ("\r\n +.", 0.0, 0),
        ("-0.", -0.0, 3),
        (" \t-90.0125E+1#", -900.125, 13),
        (".5e-1", 0.05, 5),
        ("09e", 9.0, 2),
        ("09e-", 9.0, 2),
        ("09E+z", 9.0, 2),
        ("+1.E9x", 1e9, 5),
        ("1e-320", 1e-320, 6),
        ("1e309", f64::INFINITY, 5),
        ("-1e999", f64::NEG_INFINITY, 6),
        ("1e-999", 0.0, 6),
        (".1e-999", 0.0, 7),
        ("-2e-324", -0.0, 7),
        ("-9E1234567890e1", f64::NEG_INFINITY, 13),
        ("0.000e-999", 0.0, 10),
        ("-0.0000e-999", -0.0, 12),
        ("9e0", 9.0, 3),
        ("99e90", 99e90, 5),
    ] {
        let mut m = Machine::new(1000);
        let p = m.alloc(src.len() as u64 + 1).unwrap();
        let end = m.alloc(8).unwrap();
        for (i, b) in src.bytes().chain([0]).enumerate() {
            m.store(p + i as u64, 8, b.into()).unwrap();
        }
        m.refuel(src.len() as u64);
        assert!(m.strtod(p, end).is_err());
        m.refuel(src.len() as u64 + 1);
        assert_eq!(m.strtod(p, end), Ok(value.to_bits()), "{src}");
        assert_eq!(m.load(end, 64), Ok(p + used), "{src}");
        m.refuel(100);
        assert_eq!(
            m.number_io("%lg", p, end),
            Ok(if used != 0 {
                1
            } else if src.trim().is_empty() {
                u32::MAX as u64
            } else {
                0
            })
        );
        assert_eq!(
            m.load(end, 64),
            Ok(if used != 0 { value.to_bits() } else { p })
        );
    }
    for src in ["0x1", "NaN", "-Infinity"] {
        let mut m = Machine::new(100);
        let p = m.alloc(src.len() as u64 + 1).unwrap();
        for (i, b) in src.bytes().chain([0]).enumerate() {
            m.store(p + i as u64, 8, b.into()).unwrap();
        }
        assert!(m.strtod(p, 0).is_err());
    }
}

#[test]
fn decimal_render_uses_rounded_exponent_and_checks_nul_space() {
    use crate::runtime::Machine;
    for (fmt, arg, text) in [
        ("%d", u64::MAX, "-1"),
        ("u%04x", 15, "u000f"),
        ("%.4x", 0, "0000"),
        ("%.4X", 0xab, "00AB"),
        ("%.4x", 0xabcdef, "abcdef"),
        ("%.4X", u64::MAX, "FFFFFFFF"),
        ("%1.15g", 1e-4f64.to_bits(), "0.0001"),
        ("%1.15g", 1e-5f64.to_bits(), "1e-05"),
        ("%1.15g", 1e14f64.to_bits(), "100000000000000"),
        ("%1.15g", 1e15f64.to_bits(), "1e+15"),
        ("%1.17g", 1e16f64.to_bits(), "10000000000000000"),
        ("%1.17g", 1e17f64.to_bits(), "1e+17"),
        ("%1.17g", 0.1f64.to_bits(), "0.10000000000000001"),
        ("%1.15g", (-0.0f64).to_bits(), "-0"),
        ("%1.15g", 999999999999999.9f64.to_bits(), "1e+15"),
    ] {
        let mut m = Machine::new(500);
        let n = text.len() as u64;
        let p = m.alloc(n + 1).unwrap();
        assert!(m.number_io(fmt, p + 1, arg).is_err());
        m.refuel(n);
        assert!(m.number_io(fmt, p, arg).is_err());
        m.refuel(n + 1);
        assert_eq!(m.number_io(fmt, p, arg), Ok(n), "{fmt} {text}");
        for (i, b) in text.bytes().chain([0]).enumerate() {
            assert_eq!(m.load(p + i as u64, 8), Ok(b.into()), "{fmt} {text}");
        }
    }
    for x in [f64::NAN, f64::NEG_INFINITY, f64::INFINITY] {
        let mut m = Machine::new(500);
        let p = m.alloc(32).unwrap();
        assert!(m.number_io("%1.15g", p, x.to_bits()).is_err());
    }
}

#[test]
fn fpclass_rejects_non_float_widths() {
    for width in [1, 16, 31, 33, 63] {
        assert!(cmp("is.fpclass", width, 0, 1).is_err());
    }
}
