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
        "%v = load <vscale x 4 x i16>, ptr %p",
        "%v = load <0 x i8>, ptr %p",
        "%v = load <8 x i1>, ptr %p",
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
