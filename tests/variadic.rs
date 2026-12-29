#![forbid(unsafe_code)]
use remelt::{Inst, codegen, interpreter, opt, parser};

const IR: &str = r#"
target triple = "x86_64-pc-linux-gnu"
declare void @llvm.va_start(ptr)
declare void @llvm.va_end(ptr)
define i64 @take(i32 %n, ...) {
  %ap = alloca [24 x i8], align 8
  call void @llvm.va_start(ptr %ap)
  %x = va_arg ptr %ap, i32
  %y = va_arg ptr %ap, i32
  %z = va_arg ptr %ap, i32
  %w = va_arg ptr %ap, i32
  %v = va_arg ptr %ap, i32
  %u = va_arg ptr %ap, i64
  %t = va_arg ptr %ap, i64
  call void @llvm.va_end(ptr %ap)
  %last = zext i32 %v to i64
  %a = add i64 %last, %u
  %b = add i64 %a, %t
  ret i64 %b
}
define i64 @probe(i64 %x) {
entry:
  br label %again
again:
  %i = phi i64 [ 0, %entry ], [ %j, %again ]
  %y = call i64 (i32, ...) @take(i32 7, i32 1, i32 2, i32 3, i32 4, i32 5, i64 %x, i64 %i)
  %j = add i64 %i, 1
  %test = icmp ult i64 %j, 128
  br i1 %test, label %again, label %done
done:
  ret i64 %y
}
"#;

#[test]
fn cursor_crosses_gp_boundary_and_reuses_call_area() {
    let mut m = parser::parse(IR).unwrap();
    assert!(matches!(m.functions[1].blocks[0][0], Inst::Alloca(_, 192)));
    for _ in 0..2 {
        let x = 1u64 << 60;
        assert_eq!(interpreter::run(&m, "probe", &[x], 100000), Ok(x + 5 + 127));
        assert_eq!(
            interpreter::run(&m, "take", &[0, 0], 100),
            Err("unknown function".into())
        );
        opt::promote(&mut m);
        opt::fold(&mut m);
    }
}

#[test]
fn reject_unsupported_variadic_shapes() {
    for bad in [
        IR.replace("x86_64", "aarch64"),
        IR.replace("gnu", "gnux32"),
        IR.replace("linux", "windows"),
        IR.replace("define i64 @take", "define fastcc i64 @take"),
        IR.replace("i32 %n", "double %n"),
        IR.replace("i64 (i32, ...)", "i64 (ptr, ...)"),
        IR.replace("i64 (i32, ...)", "i64"),
        IR.replace("call i64 (i32, ...)", "call fastcc i64 (i32, ...)"),
        IR.replace("i32 7,", "i64 7,"),
        IR.replace("i32 1,", "double 1.0,"),
        IR.replace("i32 1,", "i16 1,"),
        IR.replace("va_arg ptr %ap, i32", "va_arg ptr %ap, double"),
        IR.replace("i64 %i)", "i64 %i, i32 0) trailing"),
        IR.replace(
            "call void @llvm.va_end(ptr %ap)",
            "%bad = call void @llvm.va_end(ptr %ap)",
        ),
        IR.replace("entry:", "entry:\ncall void @llvm.va_start(ptr null)"),
        IR.replace("i64 %i)", &format!("i64 %i{})", ", i32 1".repeat(249))),
    ] {
        assert!(parser::parse(&bad).is_err(), "{bad}");
    }
}

#[test]
fn extra_fixed_stack_parameters_are_skipped() {
    let m = parser::parse(r#"
target triple = "x86_64-pc-linux-gnu"
define i64 @last(i32 %a,i32 %b,i32 %c,i32 %d,i32 %e,i32 %f,i32 %g,...) {
  %ap = alloca [24 x i8], align 8
  call void @llvm.va_start(ptr %ap)
  %v = va_arg ptr %ap, i64
  call void @llvm.va_end(ptr %ap)
  ret i64 %v
}
define i64 @probe() {
  %r = call i64 (i32,i32,i32,i32,i32,i32,i32,...) @last(i32 1,i32 2,i32 3,i32 4,i32 5,i32 6,i32 7,i64 123)
  ret i64 %r
}
"#).unwrap();
    assert_eq!(interpreter::run(&m, "probe", &[], 100), Ok(123));
}

#[test]
fn no_direct_variadic_entry_even_for_scalar_bodies() {
    let ir =
        "target triple = \"x86_64-pc-linux-gnu\"\ndefine i32 @take(i32 %n, ...) {\nret i32 %n\n}";
    let m = parser::parse(ir).unwrap();
    assert!(!codegen::generate(&m).unwrap().contains("take"));
    assert_eq!(
        interpreter::run_with_buffer(&m, "take", &mut [0], &[1], 100),
        Err("unknown function".into())
    );
}
