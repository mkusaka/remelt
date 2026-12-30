#![forbid(unsafe_code)]

use remelt::{interpreter::run, parser::parse};

fn body(code: &str) -> String {
    format!("define void @probe(ptr %p, i64 %n) {{\n  {code}\n  ret void\n}}")
}

#[test]
fn reject_calls_that_disagree_with_the_intrinsic_contract() {
    for call in [
        "%v = call i8 @llvm.bswap.i8(i8 1)",
        "%v = call i32 @llvm.ctpop.i32(i64 1)",
        "%v = call i64 @llvm.ctlz.i64(i64 %n, i1 %c)",
        "%v = call fastcc ptr @llvm.stacksave.p0()",
        "%v = call i32 @llvm.stacksave()",
        "%v = call i32 @llvm.stackrestore.p0(ptr %p)",
        "%v = call void @llvm.stackrestore.p0(ptr %p)",
        "call fastcc void @llvm.va_start(ptr %p)",
        "%v = call ptr @llvm.va_end(ptr %p)",
        "%v = call void @llvm.lifetime.start.p0(i64 1, ptr %p)",
        "call i32 @llvm.lifetime.end.p0(i64 1, ptr %p)",
        "call void @llvm.lifetime.end.p0(i64 %n, ptr %p)",
        "%v = call void @llvm.memset.p0.i64(ptr %p, i8 0, i64 1, i1 false)",
        "call i8 @llvm.memcpy.p0.p0.i64(ptr %p, ptr %p, i64 1, i1 false)",
        "call void @llvm.memmove.p0.p0.i65(ptr %p, ptr %p, i65 1, i1 false)",
        "%v = call fastcc i64 @llvm.fshr.i64(i64 0, i64 0, i64 0)",
        "%v = call i64 @llvm.fshl.i32(i64 0, i64 0, i64 0)",
        "%v = call i64 @llvm.abs.i32(i64 0, i1 false)",
        "%v = call i64 @llvm.umin.i32(i64 0, i64 0)",
        "%v = call i64 @llvm.umax.i64(i32 1, i64 0)",
        "%v = call fastcc ptr @malloc(i64 1)",
        "%v = call fastcc double @llvm.sqrt.f64(double 1.0)",
        "%v = call fastcc double @llvm.fma.f64(double 1.0, double 2.0, double 3.0)",
        "%v = call i32 @malloc(i64 1)",
        "%v = call void @free(ptr %p)",
        "%v = call ptr @calloc(i64 1, i32 1)",
        "tail ret void",
        "%v = icmp sgt ptr %p, null",
        "%v = zext i64 %n to i64",
        "%v = trunc i64 %n to i64",
        "%v = trunc i32 2 to i64",
        "%v = alloca i8, ptr %p",
    ] {
        let program = body(&format!("%c = icmp eq i64 %n, 0\n  {call}"));
        assert!(parse(&program).is_err(), "{call}");
    }
}

#[test]
fn marker_variants_and_stack_tokens_are_executable() {
    let ir = body(
        "%sp = call ptr @llvm.stacksave.p0() #3
  %slot = alloca i8
  call void @llvm.lifetime.start.p0(ptr %slot) #1
  store i8 12, ptr %slot
  call void @llvm.lifetime.end.p0(ptr %slot) #2
  call void @llvm.stackrestore.p0(ptr %sp) #4",
    )
    .replace("ptr %p, i64 %n", "");
    assert!(run(&parse(&ir).unwrap(), "probe", &[], 128).is_ok());
}

#[test]
fn callback_target_budget_counts_compatible_signatures_only() {
    let mut ir = body("%v = call i8 %p(i8 7)");
    assert!(parse(&ir).unwrap_err().contains("no matching"));
    ir.push_str("\ndefine fastcc i8 @fast(i8 %a) {\n  ret i8 %a\n}\n");
    for i in 0..64 {
        ir.push_str(&format!("define i8 @f{i}(i8 %a) {{\n  ret i8 %a\n}}\n"));
    }
    parse(&ir).unwrap();
    ir.push_str("define i8 @extra(i8 %a) {\n  ret i8 %a\n}\n");
    assert!(parse(&ir).unwrap_err().contains("too many matching"));
    let overflow = body(&format!("call void %p({})", vec!["i8 1"; 257].join(", ")));
    assert!(parse(&overflow).unwrap_err().contains("too many"));
}

#[test]
fn global_initializer_payloads_respect_declared_shape() {
    for init in [
        r#"[1 x i8] c"ab""#,
        r#"[3 x i8] c"a""#,
        r#"[1 x i8] c"\""#,
        "[1 x [0 x i8]] zeroinitializer",
        "[1 x [3 x ptr]] [[3 x i64] zeroinitializer]",
        "[1 x [3 x ptr]] [[2 x ptr] zeroinitializer]",
        "[1 x i7] zeroinitializer",
        "[1 x i8] [i8 256]",
        "[1 x i8] [i8 -129]",
        "i32 true",
        "i32 false",
        "double true",
        "float 0.1",
        "float 0x7FF8000000000001",
        "i8 1, align 1, align 1",
        "i8 1, !dbg !x",
    ] {
        let ir = format!(
            "@a = internal constant {init}\n{}",
            body("store i8 0, ptr %p")
        );
        assert!(parse(&ir).is_err(), "{init}");
    }
}

#[test]
fn nested_pointer_zero_initializer_covers_every_slot() {
    let m = parse(
        "@a = internal constant [1 x [3 x ptr]] zeroinitializer, align 8
define i64 @probe(i64 %i) {
  %p = getelementptr [1 x [3 x ptr]], ptr @a, i64 0, i64 0, i64 %i
  %v = load ptr, ptr %p, align 8
  %bits = ptrtoint ptr %v to i64
  ret i64 %bits
}",
    )
    .unwrap();
    for i in 0..3 {
        assert_eq!(run(&m, "probe", &[i], 100), Ok(0));
    }
    assert!(run(&m, "probe", &[3], 100).is_err());
}

#[test]
fn literal_record_with_array_allocates_contiguous_bytes() {
    let m = parse(
        "define i8 @probe() {
  %p = alloca {i8,[2 x i8]}
  %last = getelementptr i8, ptr %p, i64 2
  store i8 119, ptr %last
  %v = load i8, ptr %last
  ret i8 %v
}",
    )
    .unwrap();
    assert_eq!(run(&m, "probe", &[], 100), Ok(119));
}

#[test]
fn null_relative_phi_constants_cannot_name_an_allocation() {
    let src = "define i64 @probe(i1 %c) {
  br i1 %c, label %a, label %b
a:
  br label %join
b:
  br label %join
join:
  %p = phi ptr [ inttoptr (i64 16 to ptr), %a ], [ null, %b ]
  %v = ptrtoint ptr %p to i64
  ret i64 %v
}";
    let m = parse(src).unwrap();
    assert_eq!(run(&m, "probe", &[1], 128), Ok(16));
    assert_eq!(run(&m, "probe", &[0], 128), Ok(0));
    for literal in ["i64 4294967296", "i64 -1", "i32 16"] {
        assert!(parse(&src.replace("i64 16", literal)).is_err());
    }
    let load = parse(&src.replace("ptrtoint ptr %p to i64", "load i64, ptr %p")).unwrap();
    assert!(run(&load, "probe", &[1], 128).is_err());
}
