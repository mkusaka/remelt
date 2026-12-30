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
