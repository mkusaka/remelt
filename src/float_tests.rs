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
