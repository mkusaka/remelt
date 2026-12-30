#![forbid(unsafe_code)]

use remelt::{interpreter::run, parser::parse};
use std::fmt::Write;

fn reject(ir: &str, reason: &str) {
    let error = parse(ir).unwrap_err();
    assert!(error.contains(reason), "expected {reason:?}, got {error:?}");
}

const MAIN: &str = "define i8 @main() {\nret i8 42\n}\n";

#[test]
fn identifier_and_record_arity_limits_are_inclusive() {
    let name = "x".repeat(256);
    let ir = MAIN.replace("main", &name);
    assert_eq!(run(&parse(&ir).unwrap(), &name, &[], 64), Ok(42));
    reject(
        &MAIN.replace("main", &format!("{name}x")),
        "unsupported identifier",
    );
    let fields = ["i8"; 256].join(", ");
    let ir = format!(
        "%R = type {{ {fields} }}
define i8 @last() {{
    %p = alloca %R
    %q = getelementptr %R, ptr %p, i64 0, i32 255
    store i8 42, ptr %q
    %v = load i8, ptr %q
    ret i8 %v
}}"
    );
    assert_eq!(run(&parse(&ir).unwrap(), "last", &[], 1024), Ok(42));
    reject(
        &ir.replace(&fields, &format!("{fields}, i8")),
        "too many struct fields",
    );
}

#[test]
fn both_cached_and_forward_declared_record_arrays_count_nesting() {
    // The resolver visits names in lexical order. Number the leaf first to
    // exercise cached children and the root first to require recursive lookup.
    for leaf_first in [false, true] {
        let index = |i| if leaf_first { i } else { 16 - i };
        let mut ir = format!("{MAIN}%R{:02} = type {{ i8 }}\n", index(0));
        for i in 1..=16 {
            writeln!(
                ir,
                "%R{:02} = type {{ [1 x %R{:02}] }}",
                index(i),
                index(i - 1)
            )
            .unwrap();
            match i {
                15 => {
                    parse(&ir).unwrap();
                }
                16 => reject(&ir, "named struct nesting limit"),
                _ => {}
            }
        }
    }
}

#[test]
fn pair_definitions_reserve_one_ordinary_parameter_for_the_result() {
    let args = (0..256)
        .map(|i| format!("i8 %a{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let fast =
        "target triple = \"x86_64-pc-linux-gnu\"\ndefine fastcc {i8, i8} @pair() {\nunreachable\n}";
    let module = parse(fast).unwrap();
    assert_eq!(module.functions[0].args, [64]);
    for signature in [
        "fastcc {i8, i8} @pair(i8 %x, ...)",
        "{i8, i8} @pair(i8 %x, ...)",
        "{i8, i8} @pair(ptr sret(%R) %out)",
        &format!("{{i8, i8}} @pair({args})"),
    ] {
        reject(
            &format!(
                "target triple = \"x86_64-pc-linux-gnu\"\n%R = type {{i8}}\ndefine {signature} {{\nunreachable\n}}"
            ),
            "unsupported pair return convention",
        );
    }
}

#[test]
fn scalar_global_initializers_use_the_remaining_byte_budget() {
    let ir = |bytes| {
        format!(
            "@data = private constant [{bytes} x i8] zeroinitializer\n@x = internal global i64 zeroinitializer\n{MAIN}"
        )
    };
    let m = parse(&ir((1 << 20) - 8)).unwrap();
    assert_eq!(m.writable[0], [0; 8]);
    reject(&ir((1 << 20) - 7), "global byte budget exceeded");
    reject(
        &format!("@x = internal global i7 0\n{MAIN}"),
        "unsupported global width",
    );
}

#[test]
fn nested_integer_rows_require_the_declared_shape() {
    let ir = |init: &str| format!("@table = private constant {init}\n{MAIN}");
    let m = parse(&ir("[2 x [3 x i16]] zeroinitializer")).unwrap();
    assert_eq!(m.globals[0], [0; 12]);
    reject(
        &ir("[1 x [3 x i16]] [[3 x i32] zeroinitializer]"),
        "global row shape mismatch",
    );
    reject(
        &ir("[1 x [3 x i16]] [[2 x i16] zeroinitializer]"),
        "global row shape mismatch",
    );
    reject(&ir("[1 x [3 x i16]] [i16 1]"), "expected '['");
}

#[test]
fn phi_nodes_must_precede_non_phi_instructions_and_entry_has_no_incoming_edges() {
    let ir = "define i8 @join() {
entry:
    br label %exit
exit:
    %v = phi i8 [ 41, %entry ]
    %r = add i8 %v, 1
    ret i8 %r
}";
    assert_eq!(run(&parse(ir).unwrap(), "join", &[], 64), Ok(42));
    reject(
        &ir.replace("exit:", "exit:\n%first = add i8 1, 2"),
        "misplaced phi",
    );
    reject(
        &ir.replace("ret i8 %r", "br label %entry"),
        "back edge to entry",
    );
}

#[test]
fn heap_calls_require_external_lp64_names() {
    let ir = "define ptr @probe() {\n%p = call ptr @malloc(i64 1)\nret ptr %p\n}";
    reject(
        &format!("@malloc = private constant i8 0\n{ir}"),
        "expected external LP64 allocator",
    );
    reject(
        &format!("target triple = \"x86_64-pc-windows-msvc\"\n{ir}"),
        "expected external LP64 allocator",
    );
}

#[test]
fn nested_integer_tables_preserve_dimensions_and_row_order() {
    let ir = "@data = internal constant [2 x [2 x [2 x i16]]] [\
        [2 x [2 x i16]] zeroinitializer, \
        [2 x [2 x i16]] [[2 x i16] [i16 1, i16 2], [2 x i16] [i16 258, i16 4]]]
define i16 @lookup(i64 %plane, i64 %row, i64 %column) {
    %p = getelementptr [2 x [2 x [2 x i16]]], ptr @data, i64 0, i64 %plane, i64 %row, i64 %column
    %v = load i16, ptr %p
    ret i16 %v
}";
    let m = parse(ir).unwrap();
    assert_eq!(
        m.globals[0],
        [0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 2, 0, 2, 1, 4, 0]
    );
    for (i, value) in [0, 0, 0, 0, 1, 2, 258, 4].into_iter().enumerate() {
        let k = i as u64;
        assert_eq!(
            run(&m, "lookup", &[k / 4, (k / 2) % 2, k % 2], 100),
            Ok(value)
        );
    }
    for row in ["[1 x [4 x i16]]", "[2 x [4 x i8]]", "[4 x i16]"] {
        reject(
            &ir.replace(
                "[2 x [2 x i16]] zeroinitializer",
                &format!("{row} zeroinitializer"),
            ),
            "global row shape mismatch",
        );
    }
    let table = |n| {
        format!(
            "@g = private constant {}i8{} zeroinitializer\n{MAIN}",
            "[1 x ".repeat(n),
            "]".repeat(n)
        )
    };
    assert_eq!(parse(&table(16)).unwrap().globals[0], [0]);
    reject(&table(17), "global array nesting limit");
    reject(
        &format!("@g = private constant [2 x [1024 x [257 x i16]]] zeroinitializer\n{MAIN}"),
        "global byte budget exceeded",
    );
    reject(
        &format!(
            "@g = private constant [2 x [{} x [2 x i16]]] zeroinitializer\n{MAIN}",
            usize::MAX
        ),
        "global byte budget exceeded",
    );
}

#[test]
fn literal_record_table_checks_field_types_and_keeps_function_pointers() {
    let ir = r#"target triple = "x86_64-pc-linux-gnu"
%Row = type { ptr, i32 }
@ops = internal constant [2 x { ptr, i8, i8, i8, i8 }] [\
{ ptr, i8, i8, i8, i8 } zeroinitializer, \
{ ptr, i8, i8, i8, i8 } { ptr @inc, i8 41, i8 0, i8 0, i8 0 }]
define internal i32 @inc(i32 %n) {
    %v = add i32 %n, 1
    ret i32 %v
}
define i32 @lookup(i64 %i) {
    %entry = getelementptr [2 x %Row], ptr @ops, i64 0, i64 %i
    %fn = load ptr, ptr %entry
    %p = getelementptr %Row, ptr %entry, i64 0, i32 1
    %n = load i32, ptr %p
    %v = call i32 %fn(i32 %n)
    ret i32 %v
}
"#;
    let ir = ir.replace("\\\n", "");
    let m = parse(&ir).unwrap();
    assert_eq!(m.globals[0].len(), 32);
    assert_eq!(&m.globals[0][..16], &[0; 16]);
    assert_eq!(&m.globals[0][24..], &[41, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(run(&m, "lookup", &[1], 100), Ok(42));
    assert!(run(&m, "lookup", &[0], 100).is_err());
    for ty in ["{ ptr, i32 }", "{ ptr, [4 x i8] }", "%Row"] {
        reject(
            &ir.replace(
                "{ ptr, i8, i8, i8, i8 } zeroinitializer",
                &format!("{ty} zeroinitializer"),
            ),
            "global record element type mismatch",
        );
    }
    reject(
        &ir.replace("[2 x { ptr", "[65537 x { ptr"),
        "global byte budget exceeded",
    );
}
