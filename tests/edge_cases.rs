#![forbid(unsafe_code)]

use remelt::{codegen, interpreter::run, opt, parser::parse};
use std::{fs, process::Command};

fn rejects(ir: &str, diagnostic: &str) {
    let err = parse(ir).unwrap_err();
    assert!(
        err.contains(diagnostic),
        "{diagnostic:?} missing in {err:?}"
    );
}

#[test]
fn module_and_local_resource_limits_are_enforced() {
    rejects(&" ".repeat(8 * 1024 * 1024 + 1), "module too large");
    rejects(&" ".repeat(65537), "line too long");
    rejects(
        &format!("define void @f() {{\n{}\n}}", "ret void\n".repeat(65537)),
        "too many instructions",
    );
    rejects(
        &"define void @f() {\nret void\n}\n".repeat(1025),
        "too many functions",
    );
    let params = (0..257)
        .map(|n| format!("i8 %a{n}"))
        .collect::<Vec<_>>()
        .join(",");
    rejects(
        &format!("define void @f({params}) {{\nret void\n}}"),
        "too many arguments",
    );
    let cases = (0..513)
        .map(|n| format!("i16 {n}, label %end"))
        .collect::<Vec<_>>()
        .join("\n");
    rejects(
        &format!(
            "define void @f(i16 %x) {{\nswitch i16 %x, label %end [\n{cases}\n]\nend:\nret void\n}}"
        ),
        "bad, duplicate or excessive switch cases",
    );
}

#[test]
fn reject_invalid_signatures_and_layouts() {
    for (ir, diagnostic) in [
        (
            "define void @f(i32 %x, i32 %x) {\nret void\n}",
            "duplicate argument",
        ),
        (
            "define void @f(i32 %x) {\nx:\nret void\n}",
            "label collides",
        ),
        (
            "define void @f() {\nret void\n}\ndefine void @f() {\nret void\n}",
            "duplicate function",
        ),
        ("define void @f() {\n}", "missing basic block"),
        ("define void @f()\n{\nret void\n}", "opening brace"),
        (
            "define void @f(ptr align 3 %p) {\nret void\n}",
            "invalid alignment",
        ),
        ("target datalayout = \"e-p0:32:32\"", "little-endian"),
        ("target datalayout = \"E-p:64:64\"", "little-endian"),
        ("target datalayout = e", "invalid target layout"),
    ] {
        rejects(ir, diagnostic);
    }
}

#[test]
fn reject_ill_typed_instructions_at_their_source() {
    for (op, diagnostic) in [
        ("alloca [bad x i8]", "invalid array length"),
        ("alloca [16777217 x i8]", "array too large"),
        ("alloca i11", "unsupported memory layout"),
        ("icmp eq float 0.0, 0.0", "icmp cannot compare floats"),
        ("icmp xxx i1 1, 1", "unknown comparison"),
        ("icmp ult ptr %p, null", "null pointer comparisons"),
        ("fcmp xxx float 0.0, 1.0", "unknown float comparison"),
        ("fcmp oeq i32 0, 1", "expected float"),
        ("fpext double 1.0 to float", "invalid floating cast"),
        ("zext i8 1 to i8", "invalid cast widths"),
        ("select i1 %c, i8 1, i16 2", "select types differ"),
        ("fneg float 0x1234", "16 hexadecimal digits"),
        ("fneg float 0x7FF0000000000001", "NaN payload"),
        ("fneg float 0xZZZZZZZZZZZZZZZZ", "invalid floating literal"),
        ("fneg float 0.1", "inexact float"),
        ("fneg float 1", "unsupported floating literal"),
        ("fneg float nope", "expected floating literal"),
        (
            "getelementptr [2 x i8], ptr %p, float 1.0, i64 0",
            "expected integer",
        ),
        (
            "call i16 @llvm.bswap.i16(i8 0)",
            "unary argument type mismatch",
        ),
        ("call i8 @llvm.bswap.i8(i8 0)", "invalid byte swap"),
        ("call i8 @llvm.ctlz.i8(i8 1, i1 %c)", "constant poison flag"),
        (
            "call i8 @llvm.umax.i8(i8 1, i16 2)",
            "intrinsic argument type",
        ),
        (
            "call i8 @llvm.umax.i16(i8 1, i8 2)",
            "unsupported intrinsic",
        ),
        (
            "call i8 @llvm.lifetime.start.p0(ptr %p)",
            "invalid lifetime",
        ),
        ("call i8 @f(ptr %p, i1 %c)", "call result type mismatch"),
        ("call i32 @f(ptr %p, i8 0)", "call argument type mismatch"),
    ] {
        let ir = format!("define i32 @f(ptr %p, i1 %c) {{\n%v = {op}\nret i32 0\n}}");
        let error = parse(&ir).unwrap_err();
        assert!(
            error.starts_with("line 2:") && error.contains(diagnostic),
            "{op}: {error}"
        );
    }
}

#[test]
fn reject_invalid_memory_intrinsics() {
    for (op, diagnostic) in [
        (
            "@llvm.memset.p0.i32(ptr %p, i8 0, i32 4, i1 true)",
            "volatile memory",
        ),
        (
            "@llvm.memset.p0.i32(ptr %p, i32 0, i32 4, i1 false)",
            "memory intrinsic argument",
        ),
        (
            "@llvm.memset.p0.i65(ptr %p, i8 0, i65 4, i1 false)",
            "invalid memory intrinsic",
        ),
        ("@llvm.memset.p0.invalid()", "invalid length width"),
        (
            "@llvm.lifetime.start.p0(i64 %n, ptr %p)",
            "constant lifetime size",
        ),
    ] {
        rejects(
            &format!("define void @f(ptr %p, i64 %n) {{\ncall void {op}\nret void\n}}"),
            diagnostic,
        );
    }
}

#[test]
fn lifetime_copy_and_returns_survive_round_trip() {
    let m = parse(
        r#"define i32 @read(ptr align 4 dereferenceable(4) %src) {
  %p = alloca i32
  call void @llvm.lifetime.start.p0(i64 4, ptr %p) #1
  call void @llvm.memcpy.p0.p0.i64(ptr %p, ptr %src, i64 4, i1 false) #1
  %v = load i32, ptr %p
  call void @llvm.lifetime.end.p0(i64 4, ptr %p) #1
  %s = call i32 @llvm.smax.i32(i32 %v, i32 1) #1
  %out = call i32 @llvm.ctpop.i32(i32 %s) #1
  ret i32 %out
}
define i32 @main() {
  %slot = alloca i32
  store i32 7, ptr %slot
  %result = call i32 @read(ptr %slot)
  ret i32 %result
}
"#,
    )
    .unwrap();
    assert_eq!(run(&m, "main", &[], 100), Ok(3));
    assert!(codegen::generate(&m).is_ok());
    assert_eq!(run(&m, "read", &[], 100).unwrap_err(), "argument count");
    assert_eq!(
        run(&m, "unknown", &[], 100).unwrap_err(),
        "unknown function"
    );
    assert_eq!(
        remelt::interpreter::run_with_buffer(&m, "read", &mut [0], &vec![1; 65536], 100)
            .unwrap_err(),
        "argument count"
    );
}

#[test]
fn folded_conditional_preserves_fuel_and_avoids_untaken_traps() {
    for cond in ["true", "false"] {
        let mut m = parse(&format!("define i32 @test() {{\nbr i1 {cond}, label %ok, label %trap\nok:\nret i32 7\ntrap:\n%x = udiv i32 1, 0\nret i32 %x\n}}")).unwrap();
        let expected: Vec<_> = (0..=4).map(|n| run(&m, "test", &[], n)).collect();
        assert_eq!(opt::fold(&mut m), 1);
        for (n, result) in expected.into_iter().enumerate() {
            assert_eq!(run(&m, "test", &[], n as u64), result);
        }
    }
}

#[test]
fn memory_promotion_requires_consistent_local_widths() {
    for ir in [
        "store i32 4, ptr %p",
        "%slot = alloca i64\nstore i32 4, ptr %slot",
        "%slot = alloca i32\nstore i32 4, ptr %slot\n%x = load i8, ptr %slot",
    ] {
        let mut m = parse(&format!("define void @test(ptr %p) {{\n{ir}\nret void\n}}")).unwrap();
        assert_eq!(opt::promote(&mut m), 0);
    }
    let mut m = parse("define i16 @test() {\n%slot = alloca i8\nstore i8 4, ptr %slot\n%x = load i8, ptr %slot\n%v = zext nneg i8 %x to i16\nret i16 %v\n}").unwrap();
    assert_eq!(opt::promote(&mut m), 3);
    assert_eq!(run(&m, "test", &[], 5), Ok(4));
}

#[test]
fn recursion_stops_at_depth_bound() {
    let m = parse("define void @f() {\ncall void @f()\nret void\n}").unwrap();
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            assert_eq!(run(&m, "f", &[], 1000).unwrap_err(), "call depth");
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn cli_rejects_invalid_inputs_without_echoing_paths() {
    let bin = env!("CARGO_BIN_EXE_remelt");
    let dir = std::env::temp_dir().join(format!("remelt-edges-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("valid.ll"), "define i32 @main() {\nret i32 42\n}").unwrap();
    fs::write(dir.join("invalid.ll"), [0xff]).unwrap();
    fs::write(dir.join("invalid.bc"), []).unwrap();
    fs::File::create(dir.join("big.ll"))
        .unwrap()
        .set_len(8 * 1024 * 1024 + 1)
        .unwrap();
    let run_cli = |args: &[&str]| {
        Command::new(bin)
            .current_dir(&dir)
            .args(args)
            .output()
            .unwrap()
    };
    for (args, msg) in [
        (&["invalid.ll"][..], "cannot read UTF-8 IR"),
        (&["invalid.bc"], "invalid or incompatible LLVM inputs"),
        (&["big.ll"], "module too large"),
        (&["valid.ll", "--link", "."], "expected regular link input"),
        (&["valid.ll", "--link", "big.ll"], "linked inputs too large"),
        (&["run", "valid.ll", "--fuel", "bad"], "invalid fuel"),
        (
            &["run", "valid.ll", "--", "main", "-5"],
            "expected unsigned argument bits",
        ),
    ] {
        let result = run_cli(args);
        assert!(!result.status.success());
        assert_eq!(
            String::from_utf8(result.stderr).unwrap(),
            format!("remelt: {msg}\n")
        );
    }
    let mut many = vec!["valid.ll"];
    for _ in 0..128 {
        many.extend(["--link", "valid.ll"]);
    }
    assert_eq!(run_cli(&many).stderr, b"remelt: too many input modules\n");
    assert!(run_cli(&["--help"]).status.success());
    assert_eq!(run_cli(&["check", "valid.ll"]).stdout, b"1 functions\n");
    assert!(
        run_cli(&["valid.ll"])
            .stdout
            .starts_with(b"#![forbid(unsafe_code)]")
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn float_intrinsics_require_matching_precision() {
    for (call, msg) in [
        (
            "@llvm.fma.f64(float 0.0, float 1.0, float 2.0)",
            "invalid multiply-add precision",
        ),
        (
            "@llvm.fmuladd.f32(float 0.0, double 1.0, float 2.0)",
            "multiply-add argument type mismatch",
        ),
    ] {
        rejects(
            &format!("define float @f() {{\n%v = call float {call}\nret float %v\n}}"),
            msg,
        );
    }
    let mut m = parse("define float @f() {\n%v = call float @llvm.fma.f32(float 2.0, float 3.0, float -1.0) #1\nret float %v\n}").unwrap();
    assert_eq!(opt::fold(&mut m), 1);
    assert_eq!(run(&m, "f", &[], 2), Ok(u64::from(5.0f32.to_bits())));
}

#[test]
fn switch_lowering_routes_repeated_edges_and_default() {
    let m = parse(
        r#"define i8 @route(i8 %x) {
entry:
  switch i8 %x, label %other [
    i8 3, label %join
    i8 9, label %join
  ]
other:
  br label %join
join:
  %out = phi i8 [ 7, %entry ], [ 7, %entry ], [ 11, %other ]
  ret i8 %out
}
"#,
    )
    .unwrap();
    assert!(codegen::generate(&m).is_ok());
    for x in 0..=255 {
        let expected = if matches!(x, 3 | 9) { 7 } else { 11 };
        assert_eq!(run(&m, "route", &[x], 10), Ok(expected));
    }
    for (selector, reason) in [("%x", "nonconstant switch"), ("3", "duplicate")] {
        rejects(
            &format!(
                "define void @f(i8 %x) {{\nswitch i8 %x, label %end [ i8 3, label %end i8 {selector}, label %end ]\nend:\nret void\n}}"
            ),
            reason,
        );
    }
}

#[test]
fn large_linear_control_flow_respects_both_local_and_module_limits() {
    use std::fmt::Write;
    let mut text = String::from("define i32 @deep() {\n");
    for i in 0..4095 {
        writeln!(text, "b{i}:\nbr label %b{}", i + 1).unwrap();
    }
    let module = parse(&format!("{text}b4095:\nret i32 13\n}}")).unwrap();
    assert_eq!(run(&module, "deep", &[], 4096), Ok(13));
    assert_eq!(run(&module, "deep", &[], 4095), Err("out of fuel".into()));
    rejects(
        &format!("{text}b4095:\nbr label %b4096\nb4096:\nret i32 13\n}}"),
        "excessive blocks",
    );

    let mut funcs = String::new();
    for n in 0..16 {
        funcs.push_str(&text.replace("@deep", &format!("@deep{n}")));
        funcs.push_str("b4095:\nret i32 13\n}\n");
    }
    // Exactly 131,072 body lines spread over sixteen functions.
    assert_eq!(parse(&funcs).unwrap().functions.len(), 16);
    funcs.push_str("define void @extra() {\nret void\n}");
    rejects(&funcs, "too many instructions");
}

#[test]
fn nonzero_array_base_steps_by_a_complete_row() {
    let m = parse("define i8 @read(ptr %p) {\n%v = getelementptr [2 x i8], ptr %p, i64 1, i64 0\n%x = load i8, ptr %v\nret i8 %x\n}").unwrap();
    let mut data = [10u8, 20, 30];
    assert_eq!(
        remelt::interpreter::run_with_buffer(&m, "read", &mut data, &[], 100),
        Ok(30)
    );
    assert!(remelt::interpreter::run_with_buffer(&m, "read", &mut data[..2], &[], 100).is_err());
}
