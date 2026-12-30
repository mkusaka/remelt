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
        "%v = load <4 x float>, ptr %p",
        "%v = insertelement <2 x i8> poison, i8 1, i32 2",
        "%v = extractelement <2 x i8> poison, i64 0",
        "%v = extractelement <2 x i8> zeroinitializer, i8 %k",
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
        "br label %b\nb:\n%v = phi <2 x i8> [ poison, %entry ]",
        "%a = add <2 x i8> zeroinitializer, zeroinitializer\nbr label %b\nb:\n%v = phi <2 x i16> [ %a, %entry ]",
        "%a = insertelement <2 x i8> poison, i8 4, i32 0\nbr label %b\nb:\n%v = phi <2 x i8> [ %a, %entry ]",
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
