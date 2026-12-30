#![forbid(unsafe_code)]
use remelt::{interpreter, opt, parser};

#[test]
fn funnel_count_reduction_and_distinct_inputs() {
    for w in 1..=64 {
        let mask = (1u128 << w) - 1;
        for direction in ["fshl", "fshr"] {
            let ir = format!(
                "define i{w} @f(i{w} %a, i{w} %b, i{w} %k) {{\n%r = call i{w} @llvm.{direction}.i{w}(i{w} %a,i{w} %b,i{w} %k)\nret i{w} %r\n}}"
            );
            let mut m = parser::parse(&ir).unwrap();
            for _ in 0..2 {
                for k in [0, 1, w - 1, w, w + 1, 2 * w, u64::MAX] {
                    for (a, b) in [
                        (0x23456789abcdef01u64, 0xfdb97531eca86420u64),
                        (u64::MAX, 0),
                        (0, u64::MAX),
                    ] {
                        let n = (k & mask as u64) % w;
                        let pair = ((u128::from(a) & mask) << w) | (u128::from(b) & mask);
                        let value = if direction == "fshl" {
                            (pair << n) >> w
                        } else {
                            pair >> n
                        };
                        assert_eq!(
                            interpreter::run(&m, "f", &[a, b, k], 128),
                            Ok((value & mask) as u64),
                            "{direction} i{w} count {k}"
                        );
                    }
                }
                opt::narrow_unsigned(&mut m);
                opt::fold(&mut m);
            }
        }
    }
}

#[test]
fn all_signed_byte_pairs_saturate() {
    let m = parser::parse(
        r#"
define i8 @add(i8 %x, i8 %y) {
  %r = call i8 @llvm.sadd.sat.i8(i8 %x,i8 %y)
  ret i8 %r
}
define i8 @sub(i8 %x, i8 %y) {
  %r = call i8 @llvm.ssub.sat.i8(i8 %x,i8 %y)
  ret i8 %r
}
"#,
    )
    .unwrap();
    for x in i8::MIN..=i8::MAX {
        for y in i8::MIN..=i8::MAX {
            let args = [x as u8 as u64, y as u8 as u64];
            for (name, expected) in [("add", x.saturating_add(y)), ("sub", x.saturating_sub(y))] {
                assert_eq!(
                    interpreter::run(&m, name, &args, 32),
                    Ok(expected as u8 as u64)
                );
            }
        }
    }
}

#[test]
fn branch_hints_and_rejections() {
    let ir = r#"define i8 @f(i8 %x) {
  %a = call i8 @llvm.expect.i8(i8 %x, i8 0)
  %b = call i8 @llvm.expect.with.probability.i8(i8 %a, i8 1, double 0.75)
  ret i8 %b
}"#;
    let m = parser::parse(ir).unwrap();
    assert_eq!(interpreter::run(&m, "f", &[223], 100), Ok(223));
    for bad in [
        ir.replace("0.75", "1.01"),
        ir.replace("0.75", "-0.25"),
        ir.replace("0.75", "0x7FF8000000000000"),
        ir.replace("0.75", "%x"),
        ir.replace("expect.i8", "expect.i16"),
        ir.replace("expect.i8", "fshl.i8"),
        ir.replace("expect.i8", "fshr.i8"),
        ir.replace("i8 0", "i32 0"),
        ir.replace("i8 0", "i8 0,i8 3"),
        ir.replace("call i8", "call fastcc i8"),
        ir.replace("double 0.75", "float 0.75"),
    ] {
        assert!(parser::parse(&bad).is_err(), "{bad}");
    }
}

#[test]
fn three_way_comparison_respects_both_widths() {
    for (input, result) in [(1, 2), (7, 3), (8, 32), (32, 32), (64, 2), (64, 64)] {
        let top = 1u64 << (input - 1);
        let mask = u64::MAX >> (64 - result);
        for kind in ["scmp", "ucmp"] {
            let ir = format!(
                "define i{result} @cmp(i{input} %x, i{input} %y) {{\n%r = call i{result} @llvm.{kind}.i{result}.i{input}(i{input} %x, i{input} %y)\nret i{result} %r\n}}"
            );
            let mut m = parser::parse(&ir).unwrap();
            for _ in 0..2 {
                for a in [0, 1, top - 1, top, top | (top - 1)] {
                    for b in [0, 1, top - 1, top, top | (top - 1)] {
                        let bias = if kind == "scmp" { top } else { 0 };
                        let expected = match (a ^ bias).cmp(&(b ^ bias)) {
                            std::cmp::Ordering::Less => mask,
                            std::cmp::Ordering::Equal => 0,
                            std::cmp::Ordering::Greater => 1,
                        };
                        assert_eq!(interpreter::run(&m, "cmp", &[a, b], 64), Ok(expected));
                    }
                }
                opt::narrow_unsigned(&mut m);
                opt::fold(&mut m);
            }
            for bad in [
                ir.replace(&format!("i{result}.i{input}("), "i1.i0("),
                ir.replace(&format!(".i{input}("), ".i65("),
            ] {
                assert!(parser::parse(&bad).is_err());
            }
        }
    }
}

#[test]
fn vector_comparison_keeps_input_and_result_shapes_distinct() {
    let ir = r#"
define i16 @cmp(i8 %x, i8 %y) {
  %a = insertelement <2 x i8> zeroinitializer, i8 %x, i32 1
  %b = insertelement <2 x i8> zeroinitializer, i8 %y, i32 1
  %v = call <2 x i16> @llvm.scmp.v2i16.v2i8(<2 x i8> %a, <2 x i8> %b)
  %r = extractelement <2 x i16> %v, i32 1
  ret i16 %r
}
"#;
    let m = parser::parse(ir).unwrap();
    for (x, y, v) in [(0, 0, 0), (255, 0, 65535), (127, 128, 1)] {
        assert_eq!(interpreter::run(&m, "cmp", &[x, y], 64), Ok(v));
    }
    for (from, to) in [
        ("v2i16.v2i8", "v2i8.v2i16"),
        ("v2i16.v2i8", "v2i16"),
        ("<2 x i8> %b", "<2 x i16> %b"),
        ("v2i16.v2i8", "v3i16.v2i8"),
        ("v2i16.v2i8", "v2i16.v3i8"),
        ("scmp", "other"),
    ] {
        assert!(parser::parse(&ir.replace(from, to)).is_err());
    }
}
