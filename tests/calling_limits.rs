#![forbid(unsafe_code)]

use remelt::interpreter::run;
use remelt::parser::{abi_record_arguments, abi_signatures, parse};

const SYSV: &str = "target triple = \"x86_64-pc-linux-gnu\"\n";

fn reject(ir: &str, reason: &str) {
    let message = parse(ir).unwrap_err();
    assert!(message.contains(reason), "expected {reason}, got {message}");
}

#[test]
fn variadic_calls_allow_an_empty_tail_but_require_fixed_arguments() {
    let ir = format!(
        "{SYSV}{}",
        r#"
define void @sink(...) {
  %ap = alloca [24 x i8], align 8
  call void @llvm.va_start(ptr %ap) #0
  call void @llvm.va_end(ptr %ap) #0
  ret void
}
define i32 @first(i32 %x, ...) {
  ret i32 %x
}
define i32 @test() {
  call void (...) @sink() #0
  %v = call i32 (i32, ...) @first(i32 37)
  ret i32 %v
}
attributes #0 = { nounwind }
"#
    );
    assert_eq!(run(&parse(&ir).unwrap(), "test", &[], 1024), Ok(37));
    for (from, to, why) in [
        ("@first(i32 37)", "@first()", "missing fixed argument"),
        (
            "@first(i32 %x, ...)",
            "@first(i32 %x)",
            "variadic signature mismatch",
        ),
        (
            "call i32 (i32, ...)",
            "call i64 (i32, ...)",
            "variadic signature mismatch",
        ),
        (
            "call void (...) @sink()",
            "%bad = call void (...) @sink()",
            "void call has result",
        ),
    ] {
        let changed = ir.replace(from, to);
        assert_ne!(changed, ir);
        reject(&changed, why);
    }
}

#[test]
fn va_arg_requires_a_sysv_target_and_promoted_type() {
    let getter = "define i32 @read(ptr %ap) {\n%a = va_arg ptr %ap, i32\nret i32 %a\n}\n";
    parse(&format!("{SYSV}{getter}")).unwrap();
    reject(getter, "unsupported va_arg ABI or type");
    reject(
        &format!("{SYSV}{}", getter.replace("i32", "i16")),
        "unsupported va_arg ABI or type",
    );
}

#[test]
fn aggregate_arity_and_poison_are_checked_at_use() {
    let last = |n: usize| {
        let fields = vec!["i8"; n].join(", ");
        format!(
            "define i8 @last() {{\n%v = extractvalue {{ {fields} }} zeroinitializer, {}\nret i8 %v\n}}\n",
            n - 1
        )
    };
    assert_eq!(run(&parse(&last(16)).unwrap(), "last", &[], 32), Ok(0));
    reject(&last(17), "too many aggregate fields");
    let ir = r#"
define i8 @field(i8 %x) {
  %a = insertvalue { i8, i8 } { i8 poison, i8 37 }, i8 poison, 0
  %v = extractvalue { i8, i8 } %a, 1
  ret i8 %v
}
"#;
    assert_eq!(run(&parse(ir).unwrap(), "field", &[0], 64), Ok(37));
    reject(
        &ir.replace("%a, 1", "%a, 0"),
        "observed poison aggregate field",
    );
    reject(
        &ir.replace("i8 37", "i8 %x"),
        "expected typed aggregate constant",
    );
}

#[test]
fn overflow_intrinsic_rejects_code_and_data_name_collisions() {
    let ir = r#"
define i1 @overflow(i8 %x) {
  %v = call { i8, i1 } @llvm.uadd.with.overflow.i8(i8 %x, i8 1) #0
  %flag = extractvalue { i8, i1 } %v, 1
  ret i1 %flag
}
attributes #0 = { nounwind }
"#;
    let m = parse(ir).unwrap();
    assert_eq!(run(&m, "overflow", &[254], 64), Ok(0));
    assert_eq!(run(&m, "overflow", &[255], 64), Ok(1));
    for clash in [
        "define i8 @llvm.uadd.with.overflow.i8() {\nret i8 0\n}\n",
        "@llvm.uadd.with.overflow.i8 = private constant i8 0\n",
    ] {
        reject(
            &format!("{clash}{ir}"),
            "intrinsic conflicts with local definition",
        );
    }
}

#[test]
fn scalar_exports_exclude_non_c_calling_conventions_without_reindexing() {
    let ir = format!(
        "{SYSV}{}",
        r#"
define fastcc i32 @fast(i32 %x) {
  ret i32 %x
}
define i32 @variable(i32 %x, ...) {
  ret i32 %x
}
define i32 @ordinary(i32 %x) {
  ret i32 %x
}
"#
    );
    parse(&ir).unwrap();
    let signatures = abi_signatures(&ir).unwrap();
    let [None, None, Some(last)] = signatures.as_slice() else {
        panic!("unexpected export positions")
    };
    assert_eq!(last.name, "ordinary");
}

#[test]
fn record_parameter_conventions_require_a_fixed_sysv_signature() {
    let ir = format!(
        "{SYSV}%R = type {{ i8, i32 }}\ndefine void @put(ptr sret(%R) %out) {{\nret void\n}}\n"
    );
    parse(&ir).unwrap();
    for signature in [
        "void @put(ptr sret(%R) %out, ...)",
        "fastcc void @put(ptr sret(%R) %out)",
    ] {
        let changed = ir.replace("void @put(ptr sret(%R) %out)", signature);
        reject(
            &changed,
            "record parameters require a fixed x86-64 Linux C function",
        );
    }
    reject(
        &ir.replace("ptr sret", "i32 %x, ptr sret"),
        "expected leading sret pointer and void return",
    );
    reject(
        &ir.replace("void @put", "i32 @put")
            .replace("ret void", "ret i32 0"),
        "expected leading sret pointer and void return",
    );
    let args = abi_record_arguments(&ir).unwrap();
    assert_eq!(args["put"][&0], "s:i8,i32");
}

#[test]
fn incomplete_record_descriptions_cannot_advertise_dense_abi_fields() {
    // The signature reader runs after validation. Even in isolation,
    // incomplete metadata must not manufacture a usable dense layout.
    for declaration in [
        "% = type { i8 }",
        "%R",
        "%R = type opaque",
        "%R = type { [2 x i8] }",
        "%R = type { i8 i32 }",
    ] {
        let ir =
            format!("{declaration}\ndefine void @consume(ptr byval(%R) %p) {{\nret void\n}}\n");
        let args = abi_record_arguments(&ir).unwrap();
        assert_eq!(args["consume"][&0], "b:opaque", "{declaration}");
    }
}

#[test]
fn record_stride_is_charged_before_zero_initialization() {
    let state = |prefix: usize| {
        format!(
            "%R = type {{ i32, i8 }}\n@first = private constant [{prefix} x i8] zeroinitializer\n@last = private constant %R zeroinitializer\ndefine i32 @read() {{\nret i32 1\n}}\n"
        )
    };
    let m = parse(&state((1 << 20) - 8)).unwrap();
    assert_eq!(m.globals[1], [0; 8]);
    reject(&state((1 << 20) - 7), "global byte budget exceeded");
}
