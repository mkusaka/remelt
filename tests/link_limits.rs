#![forbid(unsafe_code)]

use remelt::{
    interpreter::{run, run_with_buffer},
    parser::parse,
};
use std::fmt::Write;

fn reject(ir: &str, message: &str) {
    let error = parse(ir).unwrap_err();
    assert!(
        error.contains(message),
        "expected {message:?}, got {error:?}"
    );
}

const SIZE: &str = "define i64 @size(ptr %p) {
    %v = call i64 @strlen(ptr %p)
    ret i64 %v
}";
const DECL: &str = "declare dso_local ccc i64 @strlen(ptr %str)";

#[test]
fn named_library_arguments_link_once_and_preserve_local_definitions() {
    let m = parse(&format!("{SIZE}\n{DECL}")).unwrap();
    assert_eq!(m.functions.len(), 2);
    assert_eq!(m.functions[0].name, "size");
    assert_eq!(m.functions[1].name, "strlen");
    assert_eq!(run_with_buffer(&m, "size", &mut [65, 0], &[], 500), Ok(1));

    reject(
        &format!("{SIZE}\n{DECL}\ndeclare i64 @strlen(ptr)"),
        "duplicate C library declaration",
    );
    let m = parse(&format!(
        "{SIZE}\n{DECL}\ndefine i64 @strlen(ptr %p) {{\nret i64 23\n}}"
    ))
    .unwrap();
    assert_eq!(m.functions.len(), 2);
    assert_eq!(run(&m, "size", &[0], 100), Ok(23));
}

#[test]
fn unsupported_declarations_cannot_supply_a_library_body() {
    for decl in [
        "declare i64",
        "declare i64 @strlen",
        "declare i32 @strlen(ptr %p)",
        "declare i64 @strlen(ptr %x, i8 %y)",
    ] {
        reject(&format!("{SIZE}\n{decl}"), "unresolved call");
    }
    reject(
        &format!("target triple = \"x86_64-pc-windows-msvc\"\n{SIZE}\n{DECL}"),
        "unresolved call",
    );
}

#[test]
fn library_linking_counts_towards_the_function_limit() {
    let mut ir = format!("{SIZE}\n{DECL}\n");
    for i in 0..1022 {
        writeln!(ir, "define void @v{i}() {{\nret void\n}}").unwrap();
    }
    let m = parse(&ir).unwrap();
    assert_eq!(m.functions.len(), 1024);
    assert_eq!(m.functions[1023].name, "strlen");
    ir.push_str("define void @extra() {\nret void\n}\n");
    reject(&ir, "too many functions after library linking");
}

#[test]
fn function_and_module_namespaces_require_unique_definitions() {
    const MAIN: &str = "define void @entry() {\nret void\n}";
    for (line, reason) in [
        (
            "target triple = \"x86_64-pc-linux-gnu\"",
            "duplicate target triple",
        ),
        (
            "target datalayout = \"e-p:64:64\"",
            "duplicate target data layout",
        ),
        ("%record = type { i32 }", "duplicate named struct"),
    ] {
        reject(&format!("{line}\n{MAIN}\n{line}"), reason);
    }
    reject(
        &format!("@entry = private constant i8 0\n{MAIN}"),
        "global name conflicts with function",
    );
    reject(
        &format!("{MAIN}\ndefine void @unfinished() {{"),
        "missing or incomplete function",
    );
    let mut ir = format!("{MAIN}\n");
    for i in 0..1024 {
        writeln!(ir, "%type{i} = type {{ i8 }}").unwrap();
    }
    parse(&ir).unwrap();
    ir.push_str("%extra = type { i8 }");
    reject(&ir, "too many named structs");
}

#[test]
fn direct_and_indirect_calls_respect_void_results_and_argument_types() {
    for (call, reason) in [
        ("%v = call void @f(i8 1)", "void call has result"),
        ("%v = call void %callback(i8 1)", "void call has result"),
        ("call void @f(i16 1)", "call argument type mismatch"),
        ("call void %callback(i16 1)", "no matching indirect target"),
    ] {
        let ir = format!(
            "define void @f(i8 %x) {{\nret void\n}}\ndefine void @apply(ptr %callback) {{\n{call}\nret void\n}}"
        );
        reject(&ir, reason);
    }
}

#[test]
fn indirect_branch_enforces_the_destination_limit() {
    for count in [512, 513] {
        let labels = (0..count)
            .map(|i| format!("label %b{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut ir = format!(
            "define i16 @jump() {{\nindirectbr ptr blockaddress(@jump, %b511), [{labels}]\n"
        );
        for i in 0..count {
            writeln!(ir, "b{i}:\nret i16 {i}").unwrap();
        }
        ir.push('}');
        if count == 512 {
            assert_eq!(run(&parse(&ir).unwrap(), "jump", &[], 4096), Ok(511));
        } else {
            reject(&ir, "excessive indirect destinations");
        }
    }
}

#[test]
fn switch_lowering_counts_synthesized_blocks_across_terminators() {
    // Eight switches contribute 8 * 512 blocks plus two return blocks.
    let mut ir = String::from("define i16 @choose(i16 %x) {\n");
    for i in 0..8 {
        writeln!(ir, "b{i}:\nswitch i16 %x, label %b{} [", i + 1).unwrap();
        for case in 0..512 {
            writeln!(ir, "i16 {case}, label %done").unwrap();
        }
        ir.push_str("]\n");
    }
    ir.push_str("b8:\nret i16 1\ndone:\nret i16 2\n}");
    reject(&ir, "switch exceeds lowered function limits");
    // Removing two cases leaves exactly 4096 blocks.
    let shorter = ir.replacen("i16 511, label %done\n", "", 2);
    let m = parse(&shorter).unwrap();
    assert_eq!(m.functions[0].blocks.len(), 4096);
    assert_eq!(run(&m, "choose", &[512], 20000), Ok(1));
    assert_eq!(run(&m, "choose", &[511], 20000), Ok(2));
    reject(
        &ir.replacen("i16 0,", "i8 0,", 1),
        "bad, duplicate or excessive switch cases",
    );
}

#[test]
fn guest_definitions_cannot_override_reserved_intrinsics() {
    for (name, ty, args, call, reason) in [
        (
            "llvm.stacksave",
            "ptr",
            "",
            "%v = call ptr @llvm.stacksave()",
            "invalid stack intrinsic",
        ),
        (
            "llvm.va_end",
            "void",
            "ptr %p",
            "call void @llvm.va_end(ptr null)",
            "unsupported va intrinsic ABI",
        ),
        (
            "llvm.fshl.i8",
            "i8",
            "i8 %a, i8 %b, i8 %c",
            "%v = call i8 @llvm.fshl.i8(i8 1, i8 2, i8 3)",
            "invalid integer intrinsic signature",
        ),
    ] {
        let ir = format!(
            "target triple = \"x86_64-pc-linux-gnu\"\ndefine {ty} @{name}({args}) {{\nunreachable\n}}\ndefine void @f() {{\n{call}\nret void\n}}"
        );
        reject(&ir, reason);
    }
}

#[test]
fn switch_lowering_cannot_exceed_the_remaining_register_budget() {
    let mut ir = String::from("define i8 @switcher(i8 %x) {\n");
    for i in 0..16382 {
        writeln!(ir, "%v{i} = add i8 %x, 1").unwrap();
    }
    let suffix =
        "switch i8 %x, label %miss [ i8 0, label %hit ]\nmiss:\nret i8 0\nhit:\nret i8 1\n}";
    let m = parse(&format!("{ir}{suffix}")).unwrap();
    assert_eq!(m.functions[0].regs, 16384);
    assert_eq!(run(&m, "switcher", &[0], 20000), Ok(1));
    ir.push_str("%last = add i8 %x, 1\n");
    reject(
        &format!("{ir}{suffix}"),
        "switch exceeds lowered function limits",
    );
}
