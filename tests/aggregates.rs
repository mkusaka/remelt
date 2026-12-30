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

#[test]
fn record_phi_selects_every_field_from_the_same_predecessor() {
    let ir = r#"
define i32 @choose(i1 %which, i32 %x) {
entry:
  %dest = alloca i32
  br i1 %which, label %yes, label %no
yes:
  %a = insertvalue {ptr,i32} poison, ptr %dest, 0
  %b = insertvalue {ptr,i32} %a, i32 %x, 1
  br label %join
no:
  br label %join
join:
  %record = phi {ptr,i32} [ %b, %yes ], [ {ptr null, i32 11}, %no ]
  %addr = extractvalue {ptr,i32} %record, 0
  %v = extractvalue {ptr,i32} %record, 1
  %null = icmp eq ptr %addr, null
  %extra = zext i1 %null to i32
  %out = add i32 %extra, %v
  ret i32 %out
}"#;
    let mut m = parser::parse(ir).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut m);
            opt::narrow_unsigned(&mut m);
            opt::fold(&mut m);
        }
        codegen::generate(&m).unwrap();
        assert_eq!(interpreter::run(&m, "choose", &[0, 37], 100), Ok(12));
        assert_eq!(interpreter::run(&m, "choose", &[1, 37], 100), Ok(37));
    }
    for bad in [
        ir.replace("{ptr null, i32 11}", "%b"),
        ir.replace("%b, %yes", "%a, %yes"),
        ir.replace("%b, %yes", "%b, %no"),
        ir.replace("i32 11", "i64 11"),
        ir.replace("{ptr null, i32 11}", "poison"),
    ] {
        assert!(parser::parse(&bad).is_err());
    }
}

#[test]
fn aggregate_literals_observe_only_the_chosen_field() {
    let ir = "define i32 @pick(i32 %n) {\n %r = extractvalue {i8,i32} {i8 poison,i32 42}, 1\n ret i32 %r\n}";
    let m = remelt::parser::parse(ir).unwrap();
    assert_eq!(remelt::interpreter::run(&m, "pick", &[7], 64), Ok(42));
    for bad in ["i32 %n", "i32 poison", "i64 42"] {
        assert!(
            remelt::parser::parse(&ir.replace("i32 42", bad)).is_err(),
            "{bad}"
        );
    }
    let fields = vec!["i32"; 17].join(",");
    let too_many = format!(
        "define i32 @pick() {{\n %r = extractvalue {{{fields}}} zeroinitializer, 0\n ret i32 %r\n}}"
    );
    assert!(remelt::parser::parse(&too_many).is_err());
}
