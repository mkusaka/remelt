#![forbid(unsafe_code)]

use remelt::{codegen, interpreter, opt, parser};

#[test]
fn lane_order_and_overlap_after_scalarization() {
    let mut module = parser::parse(
        r#"
define i16 @f(ptr %p, i16 %k) {
  %x = load <4 x i16>, ptr %p, align 1
  %s = insertelement <2 x i16> poison, i16 %k, i32 1
  %b = shufflevector <2 x i16> %s, <2 x i16> poison, <4 x i32> <i32 1, i32 1, i32 1, i32 1>
  %v = call <4 x i16> @llvm.usub.sat.v4i16(<4 x i16> %x, <4 x i16> %b)
  %r = shufflevector <4 x i16> %v, <4 x i16> %x, <4 x i32> <i32 3, i32 2, i32 1, i32 4>
  %z = add <4 x i16> %r, <i16 1, i16 -1, i16 2, i16 3>
  %next = getelementptr i8, ptr %p, i64 1
  store <4 x i16> %z, ptr %next, align 1
  %out = extractelement <4 x i16> %z, i32 2
  ret i16 %out
}
declare <4 x i16> @llvm.usub.sat.v4i16(<4 x i16>, <4 x i16>)
"#,
    )
    .unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut module);
            opt::fold(&mut module);
        }
        for k in [0u16, 1, 100, 256, 32768, 65535] {
            let mut bytes = [42, 255, 255, 255, 0, 1, 255, 127, 0];
            let lanes = [
                32767u16.saturating_sub(k) + 1,
                256u16.saturating_sub(k).wrapping_sub(1),
                65535u16.saturating_sub(k).wrapping_add(2),
                0xff2d,
            ];
            assert_eq!(
                interpreter::run_with_buffer(&module, "f", &mut bytes, &[u64::from(k)], 100),
                Ok(u64::from(lanes[2]))
            );
            assert_eq!(bytes[0], 42);
            assert_eq!(bytes[1..], lanes.map(u16::to_le_bytes).as_flattened()[..]);
        }
        let mut short = [7; 8];
        assert!(interpreter::run_with_buffer(&module, "f", &mut short, &[2], 100).is_err());
        assert_eq!(short, [7; 8]);
        codegen::generate(&module).unwrap();
    }
}

#[test]
fn reject_unvalidated_vector_operations() {
    for body in [
        "%v = load <17 x i8>, ptr %p",
        "%v = zext <2 x i8> zeroinitializer to <3 x i16>",
        "%v = sext <2 x i16> zeroinitializer to <2 x i8>",
        "%v = trunc <2 x i16> zeroinitializer to <2 x i16>",
        "%v = trunc <2 x i8> zeroinitializer to <2 x i32>",
        "%v = sext <2 x i16> <i16 0, i16 poison> to <2 x i32>",
        "%v = call <2 x i16> @llvm.smin.v2i8(<2 x i16> zeroinitializer, <2 x i16> zeroinitializer)",
        "%v = load <vscale x 4 x i16>, ptr %p",
        "%v = load <0 x i8>, ptr %p",
        "%v = load <7 x i1>, ptr %p",
        "%v = load <4 x half>, ptr %p",
        "%v = add <4 x float> zeroinitializer, zeroinitializer",
        "%v = fmul <4 x i32> zeroinitializer, zeroinitializer",
        "%v = fcmp oeq <4 x i32> zeroinitializer, zeroinitializer",
        "%v = icmp eq <4 x float> zeroinitializer, zeroinitializer",
        "%v = shufflevector <2 x i32> zeroinitializer, <2 x i32> zeroinitializer, <2 x float> zeroinitializer",
        "%v = zext <2 x float> zeroinitializer to <2 x i64>",
        "%v = load <4 x float>, ptr %p\n%w = fadd <4 x i32> %v, zeroinitializer",
        "%v = insertelement <2 x i8> poison, i8 1, i32 2",
        "%v = extractelement <2 x i8> poison, i64 0",
        "%v = extractelement <2 x i8> zeroinitializer, i32 %k",
        "%v = extractelement <2 x i8> <i8 1>, i64 0",
        "%v = shufflevector <2 x i8> poison, <2 x i8> poison, <1 x i32> <i32 4>",
        "%v = call <2 x i8> @llvm.uadd.sat.v4i8(<2 x i8> zeroinitializer, <2 x i8> zeroinitializer)",
        "%v = load <2 x i8>, ptr %p\nstore <4 x i8> %v, ptr %p",
        "%v = load <2 x i8>, ptr %p\nstore i8 %v, ptr %p",
        "%v = insertelement <2 x i8> poison, i8 1, i32 0\nstore <2 x i8> %v, ptr %p",
        "br i1 true, label %left, label %right\nleft:\n%v = load <2 x i8>, ptr %p\nbr label %right\nright:\nstore <2 x i8> %v, ptr %p",
    ] {
        let ir = format!("define void @f(ptr %p, i8 %k) {{\n{body}\nret void\n}}");
        assert!(parser::parse(&ir).is_err(), "{body}");
    }
}

#[test]
fn integer_reductions_and_splats() {
    // Exercise signed vs unsigned extrema and wraparound of both monoids.
    let values = [250u8, 3, 12, 30];
    for (op, expected) in [
        ("add", values.into_iter().fold(0u8, u8::wrapping_add)),
        ("mul", values.into_iter().fold(1u8, u8::wrapping_mul)),
        ("or", 250 | 3 | 12 | 30),
        ("and", values.into_iter().fold(u8::MAX, |a, b| a & b)),
        ("xor", 250 ^ 3 ^ 12 ^ 30),
        ("smin", 250),
        ("smax", 30),
        ("umin", 3),
        ("umax", 250),
    ] {
        let ir = format!(
            r#"
define i8 @fold() {{
  %v = add <4 x i8> <i8 249, i8 2, i8 11, i8 29>, splat (i8 1)
  %out = call i8 @llvm.vector.reduce.{op}.v4i8(<4 x i8> %v)
  ret i8 %out
}}
"#
        );
        let module = parser::parse(&ir).unwrap();
        assert_eq!(
            interpreter::run(&module, "fold", &[], 8),
            Ok(expected.into()),
            "{op}"
        );
        assert!(interpreter::run(&module, "fold", &[], 7).is_err());
        codegen::generate(&module).unwrap();
    }
    let single=parser::parse("define i8 @single() {\n  %r = call i8 @llvm.vector.reduce.mul.v1i8(<1 x i8> <i8 19>)\n  ret i8 %r\n}\n").unwrap();
    assert_eq!(interpreter::run(&single, "single", &[], 2), Ok(19));
}

#[test]
fn reject_bad_reductions_and_incoming_vector_edges() {
    for body in [
        "%x = call i8 @llvm.vector.reduce.xor.v2i8(<2 x i8> <i8 1, i8 poison>)",
        "%x = call i16 @llvm.vector.reduce.xor.v2i8(<2 x i8> zeroinitializer)",
        "%x = call i8 @llvm.vector.reduce.xor.v4i8(<2 x i8> zeroinitializer)",
        "%x = call i8 @llvm.vector.reduce.sub.v2i8(<2 x i8> zeroinitializer)",
        "%x = call i8 @llvm.vector.reduce.xor.v2i8(<2 x i8> splat (i16 0))",
        "%x = call fastcc i8 @llvm.vector.reduce.xor.v2i8(<2 x i8> zeroinitializer)",
        "%x = shufflevector <2 x i8> zeroinitializer, <2 x i8> poison, <1 x i32> <i32 poison>\n%y = extractelement <1 x i8> %x, i32 0",
        "%x = call <2 x i8> @llvm.fshl.v2i8(<2 x i8> zeroinitializer, <2 x i8> zeroinitializer, <1 x i8> zeroinitializer)",
        "br label %b\nb:\n%v = phi <2 x i8> [ %next, %entry ]\n%next = add <2 x i8> %v, %v",
        "br label %b\nb:\n%v = phi <2 x i8> [ %arg, %entry ]",
        "%a = add <2 x i8> zeroinitializer, zeroinitializer\nbr label %b\nb:\n%v = phi <2 x i16> [ %a, %entry ]",
    ] {
        let ir = format!("define void @f(i8 %arg) {{\nentry:\n{body}\nret void\n}}\n");
        assert!(parser::parse(&ir).is_err(), "{body}");
    }
}

#[test]
fn signed_masks_and_scalar_selects() {
    let ir = r#"
define i16 @f(i8 %x, i1 %swap) {
  %v = insertelement <2 x i8> <i8 0, i8 -1>, i8 %x, i32 0
  %m = icmp slt <2 x i8> %v, <i8 0, i8 -2>
  %p = select <2 x i1> %m, <2 x i8> %v, <2 x i8> <i8 7, i8 42>
  %w = select i1 %swap, <2 x i8> %p, <2 x i8> %v
  %a = zext <2 x i8> %w to <2 x i16>
  %lo = extractelement <2 x i16> %a, i32 0
  %hi = extractelement <2 x i16> %a, i32 1
  %out = add i16 %lo, %hi
  ret i16 %out
}
"#;
    let mut m = parser::parse(ir).unwrap();
    for _ in 0..2 {
        for i in 0..256 {
            assert_eq!(interpreter::run(&m, "f", &[i, 0], 100), Ok(i + 255));
            assert_eq!(
                interpreter::run(&m, "f", &[i, 1], 100),
                Ok(42 + if i >= 128 { i } else { 7 })
            );
        }
        opt::fold(&mut m);
    }
    for bad in [
        ir.replace("2 x i1> %m", "3 x i1> %m"),
        ir.replace("2 x i1> %m", "2 x i8> %m"),
        ir.replace("  %p =", "  store <2 x i1> %m, ptr null\n  %p ="),
    ] {
        assert!(parser::parse(&bad).is_err());
    }
}

#[test]
fn packed_memory_and_lane_bitcasts() {
    let source = r#"
define i16 @swap(ptr %p, i16 %x) {
  %mask = load <16 x i1>, ptr %p, align 1
  %old = bitcast <16 x i1> %mask to i16
  %bytes = bitcast i16 %x to <2 x i8>
  %rev = shufflevector <2 x i8> %bytes, <2 x i8> poison, <2 x i32> <i32 1, i32 0>
  %new = bitcast <2 x i8> %rev to <16 x i1>
  store <16 x i1> %new, ptr %p, align 1
  ret i16 %old
}
"#;
    let mut module = parser::parse(source).unwrap();
    for _ in 0..2 {
        for i in 0..256u16 {
            let x = i * 251;
            let mut buf = (!x).to_le_bytes();
            assert_eq!(
                interpreter::run_with_buffer(&module, "swap", &mut buf, &[x.into()], 500),
                Ok(u64::from(!x))
            );
            assert_eq!(buf, x.to_be_bytes());
        }
        let mut short = [42];
        assert!(interpreter::run_with_buffer(&module, "swap", &mut short, &[1], 500).is_err());
        assert_eq!(short, [42]);
        opt::fold(&mut module);
    }
    for bad in [
        source.replace("to i16", "to i32"),
        source.replace("to <2 x i8>", "to <3 x i8>"),
        source.replace("bitcast i16 %x", "bitcast ptr %p"),
    ] {
        assert!(parser::parse(&bad).is_err());
    }
}

#[test]
fn indexed_lanes_preserve_poison_only_when_observed() {
    let mut m = parser::parse(
        r#"
define i8 @get(i8 %i, i8 %j, i1 %use) {
  %v = insertelement <3 x i8> <i8 9, i8 31, i8 55>, i8 77, i8 %i
  %x = extractelement <3 x i8> %v, i8 %j
  %y = select i1 %use, i8 %x, i8 123
  ret i8 %y
}
define i8 @narrow(i1 %i) {
  %x = extractelement <3 x i8> <i8 9, i8 31, i8 55>, i1 %i
  ret i8 %x
}
define i8 @partial(i8 %i, i8 %j) {
  %v = insertelement <3 x i8> poison, i8 77, i8 %i
  %x = extractelement <3 x i8> %v, i8 %j
  ret i8 %x
}
"#,
    )
    .unwrap();
    for _ in 0..2 {
        for i in 0..256 {
            assert_eq!(
                interpreter::run(&m, "narrow", &[i], 200),
                Ok(if i % 2 == 0 { 9 } else { 31 })
            );
            for j in [0, 1, 2, 3, 255] {
                let outcome = interpreter::run(&m, "get", &[i, j, 1], 200);
                if i < 3 && j < 3 {
                    assert_eq!(
                        outcome,
                        Ok(if i == j { 77 } else { [9, 31, 55][j as usize] })
                    );
                } else {
                    assert!(outcome.is_err());
                }
                assert_eq!(interpreter::run(&m, "get", &[i, j, 0], 200), Ok(123));
                assert_eq!(
                    interpreter::run(&m, "partial", &[i, j], 200).ok(),
                    (i == j && i < 3).then_some(77)
                );
            }
        }
        opt::fold(&mut m);
    }
}

#[test]
fn vector_field_alignment_and_stride() {
    let ir = r#"
%R = type { i8, <4 x i32>, i8 }
define i32 @f() {
  %p = alloca %R
  %a = getelementptr %R, ptr %p, i32 0, i32 1, i32 3
  store i32 12345678, ptr %a
  %b = getelementptr i8, ptr %p, i64 28
  %v = load i32, ptr %b
  ret i32 %v
}
define i16 @g() {
  %p = alloca <2 x i16>
  store <2 x i16> <i16 42, i16 77>, ptr %p
  %a = getelementptr <2 x i16>, ptr %p, i32 0, i32 1
  %v = load i16, ptr %a
  ret i16 %v
}
"#;
    let m = parser::parse(ir).unwrap();
    assert_eq!(interpreter::run(&m, "f", &[], 100), Ok(12345678));
    assert_eq!(interpreter::run(&m, "g", &[], 100), Ok(77));
    for bad in [
        ir.replace("<4 x i32>", "<3 x i32>"),
        ir.replace("<4 x i32>", "<8 x i1>"),
        format!("target datalayout = \"e-p:64:64-v128:64\"\n{ir}"),
    ] {
        assert!(parser::parse(&bad).is_err());
    }
}

#[test]
fn oversized_lane_is_poison_only_when_observed() {
    for op in ["shl", "ashr", "lshr"] {
        let mut m=parser::parse(&format!("define i8 @test(i8 %n, i32 %lane) {{\n %counts = insertelement <2 x i8> zeroinitializer, i8 %n, i32 1\n %r = {op} <2 x i8> <i8 37, i8 -128>, %counts\n %x = extractelement <2 x i8> %r, i32 %lane\n ret i8 %x\n}}")).unwrap();
        for optimized in [false, true] {
            if optimized {
                opt::fold(&mut m);
            }
            for count in [8, 9, 255] {
                assert_eq!(interpreter::run(&m, "test", &[count, 0], 100), Ok(37));
                assert_eq!(
                    interpreter::run(&m, "test", &[count, 1], 100),
                    Err("poison consumed".into())
                );
            }
        }
    }
}

#[test]
fn ordered_fp_reductions_keep_the_seed_and_round_each_lane() {
    let ir = r#"
define float @cancel(float %seed) {
  %r = call float @llvm.vector.reduce.fadd.v3f32(float %seed, <3 x float> <float 1.0, float -16777216.0, float 1.0>)
  ret float %r
}
define double @product(double %seed) {
  %r = call double @llvm.vector.reduce.fmul.v1f64(double %seed, <1 x double> <double -3.0>)
  ret double %r
}
define double @sum(double %seed) {
  %r = call double @llvm.vector.reduce.fadd.v2f64(double %seed, <2 x double> <double -0.0, double -0.0>)
  ret double %r
}
"#;
    let mut m = parser::parse(ir).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::fold(&mut m);
            opt::promote(&mut m);
        }
        assert_eq!(
            interpreter::run(&m, "cancel", &[u64::from(16777216f32.to_bits())], 4),
            Ok(u64::from(1f32.to_bits()))
        );
        assert!(interpreter::run(&m, "cancel", &[0], 3).is_err());
        for seed in [0f64, -0.0, 1.0, -2.25, 1e-200] {
            assert_eq!(
                interpreter::run(&m, "product", &[seed.to_bits()], 2),
                Ok((seed * -3.0).to_bits())
            );
            assert_eq!(
                interpreter::run(&m, "sum", &[seed.to_bits()], 3),
                Ok(seed.to_bits())
            );
        }
        codegen::generate(&m).unwrap();
    }
    for invalid in [
        ir.replace("fadd.v3f32", "fadd.v3f64"),
        ir.replace("fmul.v1f64", "fmul.v1i64"),
        ir.replace("fadd.v2f64(double %seed,", "fadd.v2f64("),
        ir.replace("fadd.v3f32(float %seed,", "fadd.v3f32(double 1.0,"),
        ir.replace("call float", "call reassoc float"),
    ] {
        assert!(parser::parse(&invalid).is_err());
    }
}

#[test]
fn float_to_integer_poison_is_local_to_observed_lanes() {
    for op in ["fptosi", "fptoui"] {
        let mut m = parser::parse(&format!(
            r#"
define i8 @cast(double %a, double %b, i32 %i) {{
  %v0 = insertelement <2 x double> zeroinitializer, double %a, i32 0
  %v = insertelement <2 x double> %v0, double %b, i32 1
  %z = {op} <2 x double> %v to <2 x i8>
  %x = extractelement <2 x i8> %z, i32 %i
  ret i8 %x
}}
"#
        ))
        .unwrap();
        for optimized in [false, true] {
            if optimized {
                opt::fold(&mut m);
                opt::promote(&mut m);
            }
            let run = |a: f64, b: f64, i| {
                interpreter::run(&m, "cast", &[a.to_bits(), b.to_bits(), i], 1000)
            };
            for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -129.0, 256.0] {
                assert_eq!(run(bad, 42.9, 1), Ok(42));
                assert_eq!(run(-0.9, bad, 0), Ok(0));
                assert!(run(bad, 42.9, 0).is_err());
                assert!(run(42.9, bad, 1).is_err());
            }
            if op == "fptosi" {
                assert_eq!(run(-128.9, 128.0, 0), Ok(128));
                assert!(run(-128.9, 128.0, 1).is_err());
            } else {
                assert_eq!(run(-1.0, 255.9, 1), Ok(255));
                assert!(run(-1.0, 255.9, 0).is_err());
            }
            codegen::generate(&m).unwrap();
        }
    }
}

#[test]
fn unary_flags_poison_only_exceptional_lanes() {
    for (op, exceptional, expected) in [("ctlz", 0, 6), ("cttz", 0, 1), ("abs", -128, 2)] {
        let ir = format!(
            r#"
define i8 @lane(i32 %i) {{
  %v = call <2 x i8> @llvm.{op}.v2i8(<2 x i8> <i8 {exceptional}, i8 2>, i1 true)
  %r = extractelement <2 x i8> %v, i32 %i
  ret i8 %r
}}
"#
        );
        let mut m = parser::parse(&ir).unwrap();
        for optimized in [false, true] {
            if optimized {
                opt::fold(&mut m);
                opt::promote(&mut m);
            }
            assert_eq!(interpreter::run(&m, "lane", &[1], 100), Ok(expected));
            assert!(interpreter::run(&m, "lane", &[0], 100).is_err());
        }
        assert!(parser::parse(&ir.replace("i1 true", "i32 1")).is_err());
        assert!(parser::parse(&ir.replace("v2i8", "v4i8")).is_err());
    }
}

#[test]
fn phi_tracks_poison_separately_per_incoming_edge_and_lane() {
    let ir = "define i8 @f(i1 %take, i1 %hi) {
entry:
  br i1 %take, label %left, label %join
left:
  %a = insertelement <2 x i8> poison, i8 4, i32 0
  br label %join
join:
  %v = phi <2 x i8> [ poison, %entry ], [ %a, %left ]
  %w = insertelement <2 x i8> %v, i8 19, i32 1
  %lo = extractelement <2 x i8> %w, i32 0
  %top = extractelement <2 x i8> %w, i32 1
  %r = select i1 %hi, i8 %top, i8 %lo
  ret i8 %r
}";
    for src in [ir.to_owned(), ir.replace("i8 4, i32 0", "i8 4, i32 1")] {
        let mut m = parser::parse(&src).unwrap();
        for _ in 0..2 {
            for take in 0..=1 {
                assert_eq!(interpreter::run(&m, "f", &[take, 1], 100), Ok(19));
                let result = interpreter::run(&m, "f", &[take, 0], 100);
                if take == 1 && src == ir {
                    assert_eq!(result, Ok(4));
                } else {
                    assert!(result.is_err());
                }
            }
            codegen::generate(&m).unwrap();
            opt::fold(&mut m);
        }
    }
}

#[test]
fn floating_intrinsics_propagate_poison_per_lane() {
    for (kind, arity, expected) in [
        ("sqrt", 1, 2.0f64),
        ("floor", 1, 4.0),
        ("ceil", 1, 4.0),
        ("round", 1, 4.0),
        ("roundeven", 1, 4.0),
        ("trunc", 1, 4.0),
        ("fma", 3, 20.0),
        ("fmuladd", 3, 20.0),
    ] {
        for missing in 0..arity {
            let mut args = vec!["<2 x double> <double 1.0, double 4.0>"; arity];
            args[missing] = "<2 x double> <double poison, double 4.0>";
            let ir = format!(
                "define i64 @probe(i32 %i) {{
  %v = call <2 x double> @llvm.{kind}.v2f64({})
  %lane = extractelement <2 x double> %v, i32 %i
  %bits = bitcast double %lane to i64
  ret i64 %bits
}}",
                args.join(", ")
            );
            let mut m = parser::parse(&ir).unwrap();
            for _ in 0..2 {
                assert_eq!(
                    interpreter::run(&m, "probe", &[1], 100),
                    Ok(expected.to_bits())
                );
                assert!(interpreter::run(&m, "probe", &[0], 100).is_err());
                codegen::generate(&m).unwrap();
                opt::fold(&mut m);
            }
        }
    }
}

#[test]
fn vector_select_observes_only_the_chosen_arm_and_mask_lane() {
    let ir = r#"
define i8 @choose(i1 %c, i32 %i) {
  %x = select i1 %c, <2 x i8> <i8 42, i8 poison>, <2 x i8> <i8 poison, i8 7>
  %r = extractelement <2 x i8> %x, i32 %i
  ret i8 %r
}
define i8 @masked(i32 %i) {
  %x = select <3 x i1> <i1 true, i1 false, i1 poison>, <3 x i8> <i8 42, i8 poison, i8 9>, <3 x i8> <i8 poison, i8 7, i8 9>
  %r = extractelement <3 x i8> %x, i32 %i
  ret i8 %r
}
define i8 @unused() {
  %x = select <2 x i1> poison, <2 x i8> zeroinitializer, <2 x i8> zeroinitializer
  %y = insertelement <2 x i8> %x, i8 5, i32 0
  %r = extractelement <2 x i8> %y, i32 0
  ret i8 %r
}"#;
    let mut module = parser::parse(ir).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut module);
            opt::fold(&mut module);
        }
        let run = |f, args: &[u64]| interpreter::run(&module, f, args, 100);
        let poison = Err("poison consumed".into());
        assert_eq!(run("choose", &[1, 0]), Ok(42));
        assert_eq!(run("choose", &[0, 1]), Ok(7));
        assert_eq!(run("choose", &[0, 0]), poison);
        assert_eq!(run("choose", &[1, 1]), poison);
        assert_eq!(run("masked", &[0]), Ok(42));
        assert_eq!(run("masked", &[1]), Ok(7));
        assert_eq!(run("masked", &[2]), poison);
        assert_eq!(run("unused", &[]), Ok(5));
        codegen::generate(&module).unwrap();
    }
}

#[test]
fn floating_arithmetic_keeps_poison_local_to_either_operand() {
    let partial = "<float 5.0, float poison>";
    let full = "<float 2.0, float 1.0>";
    for (op, left, right) in [
        ("fneg", -5.0f32, 0.0),
        ("fadd", 7.0, 7.0),
        ("fsub", 3.0, -3.0),
        ("fmul", 10.0, 10.0),
        ("fdiv", 2.5, 0.4),
        ("frem", 1.0, 2.0),
    ] {
        let cases = if op == "fneg" {
            vec![(partial.to_owned(), left)]
        } else {
            vec![
                (format!("{partial}, {full}"), left),
                (format!("{full}, {partial}"), right),
            ]
        };
        for (args, expected) in cases {
            let ir = format!(
                "define i32 @probe(i32 %i) {{
  %v = {op} <2 x float> {args}
  %lane = extractelement <2 x float> %v, i32 %i
  %bits = bitcast float %lane to i32
  ret i32 %bits
}}"
            );
            assert!(parser::parse(&ir.replace("float poison", "i32 poison")).is_err());
            assert!(parser::parse(&ir.replace("i32 %i\n", "i32 1\n")).is_err());
            let mut m = parser::parse(&ir).unwrap();
            for _ in 0..2 {
                assert_eq!(
                    interpreter::run(&m, "probe", &[0], 100),
                    Ok(u64::from(expected.to_bits()))
                );
                assert!(interpreter::run(&m, "probe", &[1], 100).is_err());
                codegen::generate(&m).unwrap();
                opt::fold(&mut m);
            }
        }
    }
}

#[test]
fn pointer_select_preserves_live_allocations_and_allows_overwriting_poison() {
    let ir = r#"
define i8 @probe(i1 %choose, i32 %lane) {
  %p = alloca i8
  %q = alloca i8
  store i8 37, ptr %p
  store i8 91, ptr %q
  %a = insertelement <3 x ptr> poison, ptr %p, i32 0
  %b = insertelement <3 x ptr> poison, ptr %q, i32 1
  %pair = select <3 x i1> <i1 true, i1 false, i1 poison>, <3 x ptr> %a, <3 x ptr> %b
  %filled = insertelement <3 x ptr> %pair, ptr %q, i32 2
  %v = select i1 %choose, <3 x ptr> %filled, <3 x ptr> %pair
  %addr = extractelement <3 x ptr> %v, i32 %lane
  %out = load i8, ptr %addr
  ret i8 %out
}"#;
    assert!(parser::parse(&ir.replace("<3 x ptr> %b", "<3 x i64> %b")).is_err());
    let mut m = parser::parse(ir).unwrap();
    for _ in 0..2 {
        let run = |choice, lane| interpreter::run(&m, "probe", &[choice, lane], 100);
        for choice in [0, 1] {
            assert_eq!(run(choice, 0), Ok(37));
            assert_eq!(run(choice, 1), Ok(91));
            assert!(run(choice, 3).is_err());
        }
        assert_eq!(run(1, 2), Ok(91));
        assert_eq!(run(0, 2), Err("poison consumed".into()));
        codegen::generate(&m).unwrap();
        opt::promote(&mut m);
        opt::fold(&mut m);
    }
}

#[test]
fn partial_comparisons_feed_masked_selects_without_poisoning_other_lanes() {
    for (comparison, expected) in [
        ("icmp ult <2 x i32> <i32 2, i32 poison>, <i32 4, i32 5>", 37),
        (
            "fcmp olt <2 x float> <float 4.0, float 5.0>, <float 2.0, float poison>",
            91,
        ),
        ("icmp ne <2 x ptr> zeroinitializer, %partial", 37),
    ] {
        let ir = format!(
            "define i8 @probe(i32 %i) {{
  %p = alloca i8
  %partial = insertelement <2 x ptr> poison, ptr %p, i32 0
  %mask = {comparison}
  %v = select <2 x i1> %mask, <2 x i8> <i8 37, i8 37>, <2 x i8> <i8 91, i8 91>
  %out = extractelement <2 x i8> %v, i32 %i
  ret i8 %out
}}"
        );
        assert!(parser::parse(&ir.replace("<2 x i1>", "<3 x i1>")).is_err());
        let mut m = parser::parse(&ir).unwrap();
        for _ in 0..2 {
            assert_eq!(interpreter::run(&m, "probe", &[0], 100), Ok(expected));
            assert_eq!(
                interpreter::run(&m, "probe", &[1], 100),
                Err("poison consumed".into())
            );
            codegen::generate(&m).unwrap();
            opt::fold(&mut m);
        }
    }
    let ir = "define i1 @overwrite() {
  %mask = icmp eq <2 x i8> poison, zeroinitializer
  %v = insertelement <2 x i1> %mask, i1 true, i32 1
  %out = extractelement <2 x i1> %v, i32 1
  ret i1 %out
}";
    assert_eq!(
        interpreter::run(&parser::parse(ir).unwrap(), "overwrite", &[], 100),
        Ok(1)
    );
}

#[test]
fn missing_integer_intrinsic_inputs_do_not_affect_other_lanes() {
    for (op, flag, expected) in [
        ("abs", ", i1 true", 258),
        ("ctlz", ", i1 true", 7),
        ("cttz", ", i1 true", 1),
        ("ctpop", "", 2),
        ("bswap", "", 513),
        ("bitreverse", "", 0x4080),
    ] {
        let ir = format!(
            "define i16 @probe(i32 %i) {{
  %v = call <2 x i16> @llvm.{op}.v2i16(<2 x i16> <i16 poison, i16 258>{flag})
  %out = extractelement <2 x i16> %v, i32 %i
  ret i16 %out
}}"
        );
        let mut m = parser::parse(&ir).unwrap();
        for _ in 0..2 {
            assert_eq!(interpreter::run(&m, "probe", &[1], 100), Ok(expected));
            assert_eq!(
                interpreter::run(&m, "probe", &[0], 100),
                Err("poison consumed".into())
            );
            codegen::generate(&m).unwrap();
            opt::fold(&mut m);
        }
    }
}

#[test]
fn integer_arithmetic_preserves_partial_operands_and_shift_limits() {
    for (op, expected) in [
        ("add", 133),
        ("sub", 129),
        ("mul", 6),
        ("and", 2),
        ("or", 131),
        ("xor", 129),
        ("shl", 12),
        ("lshr", 32),
        ("ashr", 224),
    ] {
        for (a, b) in [("poison", "zeroinitializer"), ("zeroinitializer", "poison")] {
            let ir = format!(
                "define i8 @probe(i8 %n, i32 %lane) {{
  %a = insertelement <2 x i8> {a}, i8 131, i32 1
  %b = insertelement <2 x i8> {b}, i8 %n, i32 1
  %v = {op} <2 x i8> %a, %b
  %out = extractelement <2 x i8> %v, i32 %lane
  ret i8 %out
}}"
            );
            let mut m = parser::parse(&ir).unwrap();
            for _ in 0..2 {
                let run = |n, lane| interpreter::run(&m, "probe", &[n, lane], 100);
                assert_eq!(run(2, 1), Ok(expected), "{op}");
                assert_eq!(run(2, 0), Err("poison consumed".into()), "{op}");
                if matches!(op, "shl" | "lshr" | "ashr") {
                    assert_eq!(run(8, 1), Err("poison consumed".into()), "{op}");
                }
                codegen::generate(&m).unwrap();
                opt::fold(&mut m);
            }
        }
    }
}

#[test]
fn partial_lanes_do_not_disable_integer_division_checks() {
    for op in ["udiv", "sdiv", "urem", "srem"] {
        let ir = format!(
            "define i8 @probe() {{
  %v = {op} <2 x i8> <i8 6, i8 poison>, <i8 2, i8 0>
  %out = extractelement <2 x i8> %v, i32 0
  ret i8 %out
}}"
        );
        assert!(
            parser::parse(&ir)
                .unwrap_err()
                .ends_with("observed poison vector lane")
        );
    }
}
