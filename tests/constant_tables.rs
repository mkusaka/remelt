#![forbid(unsafe_code)]
use remelt::{codegen, interpreter, opt, parser};

const TABLES: &str = r#"
%Word = type { i16 }
%Node = type { %Word, ptr }
@targets = dso_local local_unnamed_addr constant [3 x ptr] [ptr @nodes, ptr @counter, ptr @plus], align 8
@counter = internal global i32 2
@nodes = internal constant [2 x %Node] [%Node zeroinitializer, %Node { %Word { i16 7 }, ptr @grid }], align 8
@grid = dso_local constant [2 x [3 x i32]] [[3 x i32] zeroinitializer, [3 x i32] [i32 0, i32 -1, i32 33]], align 4

define i32 @plus(i32 %x) {
  %a = add i32 %x, 2
  ret i32 %a
}
define i32 @read() {
  %start = load ptr, ptr @targets
  %node = getelementptr i8, ptr %start, i64 16
  %small = load i16, ptr %node
  %wide = zext i16 %small to i32
  %p = getelementptr i8, ptr %node, i64 8
  %grid = load ptr, ptr %p
  %last = getelementptr i8, ptr %grid, i64 20
  %n = load i32, ptr %last
  %total = add i32 %wide, %n
  %f = load ptr, ptr getelementptr inbounds (i8, ptr @targets, i64 16)
  %r = call i32 %f(i32 %total)
  ret i32 %r
}
define i32 @change() {
  %p = getelementptr i8, ptr @targets, i64 8
  %slot = load ptr, ptr %p
  store i32 17, ptr %slot
  %r = load i32, ptr @counter
  ret i32 %r
}
define void @readonly() {
  %slot = load ptr, ptr @targets
  store i16 0, ptr %slot
  ret void
}
"#;

#[test]
fn linked_tables_resolve_data_and_code_before_initialization() {
    let mut m = parser::parse(TABLES).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut m);
            opt::fold(&mut m);
        }
        assert_eq!(interpreter::run(&m, "read", &[], 128), Ok(42));
        assert_eq!(interpreter::run(&m, "change", &[], 128), Ok(17));
        assert!(interpreter::run(&m, "readonly", &[], 128).is_err());
        codegen::generate(&m).unwrap();
    }
}

#[test]
fn global_initializer_types_and_addresses_must_resolve() {
    for (before, after) in [
        ("ptr @grid }", "ptr @missing }"),
        ("ptr @targets, i64 16)", "ptr @targets, i64 2147483648)"),
        ("ptr @targets, i64 16)", "ptr @plus, i64 16)"),
        ("i16 7", "i32 7"),
        ("%Word { i16 7 }", "%Node zeroinitializer"),
        ("[3 x i32] zeroinitializer", "[6 x i16] zeroinitializer"),
        ("[2 x [3 x i32]]", "[4 x [3 x i32]]"),
        ("[2 x [3 x i32]]", "[9999999999999 x [3 x i32]]"),
        ("dso_local constant", "dso_local global"),
    ] {
        assert!(TABLES.contains(before));
        assert!(
            parser::parse(&TABLES.replace(before, after)).is_err(),
            "{after}"
        );
    }
}

#[test]
fn constant_projections_follow_record_padding_and_pointer_stride() {
    let ir = TABLES.replace(
        "getelementptr inbounds (i8, ptr @targets, i64 16)",
        "getelementptr inbounds ([3 x ptr], ptr @targets, i64 0, i64 2)",
    ).replace(
        "load ptr, ptr %p\n  %last",
        "load ptr, ptr getelementptr inbounds (%Node, ptr getelementptr inbounds ([2 x %Node], ptr @nodes, i64 0, i64 1), i32 0, i32 1)\n  %last",
    );
    assert!(ir.contains("getelementptr inbounds (%Node"));
    for flags in ["nuw", "inbounds nuw", "nusw", "nusw nuw"] {
        let flagged = parser::parse(&ir.replace("inbounds (", &format!("{flags} ("))).unwrap();
        assert_eq!(interpreter::run(&flagged, "read", &[], 128), Ok(42));
    }
    let module = parser::parse(&ir).unwrap();
    assert_eq!(interpreter::run(&module, "read", &[], 128), Ok(42));
    for invalid in ["i32 2)", "i64 1)", "i32 -1)"] {
        assert!(parser::parse(&ir.replace("i32 1)", invalid)).is_err());
    }
    let nested = |count| {
        format!(
            "{}@targets{}",
            "getelementptr (i8, ptr ".repeat(count),
            ", i64 0)".repeat(count)
        )
    };
    for count in [16, 17] {
        let case = ir.replace(
            "ptr @targets, i64 0",
            &format!("ptr {}, i64 0", nested(count - 1)),
        );
        assert_eq!(parser::parse(&case).is_ok(), count == 16);
    }
}
