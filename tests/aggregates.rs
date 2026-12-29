#![forbid(unsafe_code)]

use remelt::{codegen, interpreter, opt, parser};

#[test]
fn overflow_fields_match_wide_integer_reference() {
    for w in [1, 3, 8, 17, 32, 63, 64] {
        let mask = u64::MAX >> (64 - w);
        for op in ["add", "sub", "mul"] {
            let pair = format!("{{ i{w}, i1 }}");
            let mut ir = String::new();
            for (field, ty) in [(0, format!("i{w}")), (1, "i1".to_string())] {
                ir += &format!(
                    "define {ty} @f{field}(i{w} %a, i{w} %b) {{\n%v = tail call {pair} @llvm.u{op}.with.overflow.i{w}(i{w} %a, i{w} %b)\n%r = extractvalue {pair} %v, {field}\nret {ty} %r\n}}\n"
                );
            }
            let mut m = parser::parse(&ir).unwrap();
            let samples = [0, 1, mask / 2, mask / 2 + 1, mask - 1, mask];
            for optimized in [false, true] {
                if optimized {
                    opt::promote(&mut m);
                    opt::fold(&mut m);
                }
                for a in samples {
                    for b in samples {
                        let x = u128::from(a);
                        let y = u128::from(b);
                        let value = match op {
                            "add" => x + y,
                            "sub" => x.wrapping_sub(y),
                            _ => x * y,
                        };
                        let args = &[a, b];
                        assert_eq!(
                            interpreter::run(&m, "f0", args, 100),
                            Ok(value as u64 & mask)
                        );
                        assert_eq!(
                            interpreter::run(&m, "f1", args, 100),
                            Ok(u64::from(value > u128::from(mask)))
                        );
                    }
                }
                codegen::generate(&m).unwrap();
            }
        }
    }
}

#[test]
fn immutable_record_versions_keep_field_types() {
    let ir = r#"
define i32 @f() {
  %p = alloca i32
  %a = insertvalue {ptr,float} poison, ptr %p, 0
  %b = insertvalue {ptr,float} %a, float 1.5, 1
  %c = insertvalue {ptr,float} %b, float -2.0, 1
  %q = extractvalue {ptr,float} %c, 0
  %v = extractvalue {ptr,float} %b, 1
  store float %v, ptr %q
  %r = load i32, ptr %p
  ret i32 %r
}
"#;
    let m = parser::parse(ir).unwrap();
    assert_eq!(
        interpreter::run(&m, "f", &[], 100),
        Ok(1.5f32.to_bits().into())
    );
}

#[test]
fn malformed_or_unmodeled_records_fail_closed() {
    for expr in [
        "extractvalue {i8,i1} poison, 1",
        "extractvalue {i8,i1} zeroinitializer, 2",
        "extractvalue {i8,i1} zeroinitializer, 0, 0",
        "extractvalue {i8,i1} {i8 3, i8 1}, 0",
        "insertvalue {i8,i1} poison, i1 true, 0",
        "insertvalue {i8,i1} poison, i8 3, 0\n%v = extractvalue {i8,i8} %r, 0",
        "insertvalue {i8,i1} poison, i8 3, 0\n%v = extractvalue {i8,i1} %r, 1",
        "call { i8, i1 } @llvm.umul.with.overflow.i16(i8 1, i8 2)",
        "call { i8, i1 } @llvm.umul.with.overflow.i8(i8 1, i16 2)",
        "call { i8, i8 } @llvm.uadd.with.overflow.i8(i8 1, i8 2)",
        "call { i8, i1 } @llvm.sdiv.with.overflow.i8(i8 1, i8 2)",
    ] {
        let ir = format!("define void @f() {{\n%r = {expr}\nret void\n}}");
        assert!(parser::parse(&ir).is_err(), "{expr}");
    }
}

#[test]
fn signed_extremes_and_small_widths() {
    for w in [1, 2, 3, 4, 5, 8, 16, 31, 32, 63, 64] {
        let high = 1i128 << (w - 1);
        let mask = (2 * high - 1) as u64;
        let inputs: Vec<i128> = if w <= 5 {
            (-high..high).collect()
        } else {
            vec![-high, 1 - high, -3, -2, -1, 0, 1, 2, 3, high - 2, high - 1]
        };
        for op in ["add", "sub", "mul"] {
            let pair = format!("{{i{w}, i1}}");
            let mut ir = String::new();
            for (field, ty) in [(0, format!("i{w}")), (1, "i1".to_string())] {
                ir += &format!(
                    "define {ty} @f{field}(i{w} %a, i{w} %b) {{\n%v = call {pair} @llvm.s{op}.with.overflow.i{w}(i{w} %a, i{w} %b)\n%r = extractvalue {pair} %v, {field}\nret {ty} %r\n}}\n"
                );
            }
            let mut m = parser::parse(&ir).unwrap();
            for optimized in [false, true] {
                if optimized {
                    opt::promote(&mut m);
                    opt::fold(&mut m);
                }
                for &a in &inputs {
                    for &b in &inputs {
                        let exact = match op {
                            "add" => a + b,
                            "sub" => a - b,
                            _ => a * b,
                        };
                        let args = [a as u64 & mask, b as u64 & mask];
                        for (name, value) in [
                            ("f0", exact as u64 & mask),
                            ("f1", u64::from(!(-high..high).contains(&exact))),
                        ] {
                            assert_eq!(
                                interpreter::run(&m, name, &args, 100),
                                Ok(value),
                                "{op} i{w} {a} {b} {name}"
                            );
                        }
                    }
                }
                codegen::generate(&m).unwrap();
            }
        }
    }
}
