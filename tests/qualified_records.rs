#![forbid(unsafe_code)]

use remelt::{interpreter, opt, parser};

const DAYS: &str = r#"
target datalayout = "e-p:64:64-i64:64"
target triple = "x86_64-pc-linux-gnu"
%"class.date::day" = type { i8 }
%"class.iso_week::day" = type { i8 }
%"struct.report::calendar::pair" = type { %"class.date::day", %"class.iso_week::day" }
@days = private constant [2 x %"class.date::day"] [%"class.date::day" { i8 31 }, %"class.date::day" { i8 28 }], align 1
@pair = private constant %"struct.report::calendar::pair" { %"class.date::day" { i8 3 }, %"class.iso_week::day" { i8 4 } }, align 1
define i8 @lookup(i64 %index) {
  %address = getelementptr inbounds [2 x %"class.date::day"], ptr @days, i64 0, i64 %index
  %a = load i8, ptr %address
  %field = getelementptr inbounds %"struct.report::calendar::pair", ptr @pair, i64 0, i32 1, i32 0
  %b = load i8, ptr %field
  %sum = add i8 %a, %b
  ret i8 %sum
}
"#;

#[test]
fn qualified_records_keep_namespaces_and_bounds() {
    let mut m = parser::parse(DAYS).unwrap();
    for _ in 0..2 {
        assert_eq!(interpreter::run(&m, "lookup", &[0], 100), Ok(35));
        assert_eq!(interpreter::run(&m, "lookup", &[1], 100), Ok(32));
        assert!(interpreter::run(&m, "lookup", &[2], 100).is_err());
        opt::promote(&mut m);
        opt::fold(&mut m);
    }
    for (from, to) in [
        (
            r#""class.date::day" { i8 28 }"#,
            r#""class.iso_week::day" { i8 28 }"#,
        ),
        (
            r#""class.iso_week::day" { i8 4 }"#,
            r#""class.date::day" { i8 4 }"#,
        ),
        ("class.iso_week::day", "class.date::day"),
        ("class.date::day", "class.date::"),
        ("class.date::day", "class.date:::day"),
        ("class.date::day", "class.date::8day"),
        ("class.date::day", "class.date::a b"),
        ("class.date::day", "class.date::day\\31"),
        ("class.date::day", "union.date::day"),
        ("%index", r#"%"class.date::index""#),
        ("@lookup", r#"@"class.date::lookup""#),
    ] {
        let bad = DAYS.replace(from, to);
        assert_ne!(bad, DAYS);
        assert!(parser::parse(&bad).is_err(), "{to}");
    }
}

#[test]
fn qualified_record_arguments_report_their_checked_layout() {
    let ir = r#"
target datalayout = "e-p:64:64-i64:64"
target triple = "x86_64-pc-linux-gnu"
%"struct.lib::small" = type { i32, i16 }
define i32 @copy(ptr byval(%"struct.lib::small") align 4 %p) {
  %n = load i32, ptr %p
  ret i32 %n
}
"#;
    parser::parse(ir).unwrap();
    assert_eq!(
        parser::abi_record_arguments(ir).unwrap()["copy"][&0],
        "b:i32,i16"
    );
}

#[test]
fn packed_global_literals_follow_the_declared_stride_and_stay_opaque_to_c() {
    let ir = r#"
target datalayout = "e-p:64:64-i64:64"
target triple = "x86_64-pc-linux-gnu"
%pair = type <{ i8, i32 }>
@table = private constant [2 x %pair] [%pair <{ i8 1, i32 2 }>, %pair <{ i8 3, i32 305419896 }>], align 1
define i32 @read() {
  %p = getelementptr [2 x %pair], ptr @table, i64 0, i64 1, i32 1
  %value = load i32, ptr %p, align 1
  ret i32 %value
}
define i32 @copy(ptr byval(%pair) align 1 %p) {
  ret i32 0
}
"#;
    let m = parser::parse(ir).unwrap();
    assert_eq!(m.globals[0], [1, 2, 0, 0, 0, 3, 120, 86, 52, 18]);
    assert_eq!(interpreter::run(&m, "read", &[], 100), Ok(0x12345678));
    assert_eq!(
        parser::abi_record_arguments(ir).unwrap()["copy"][&0],
        "b:opaque"
    );
    for bad in [
        ir.replace("<{ i8 1, i32 2 }>", "{ i8 1, i32 2 }"),
        ir.replace("<{ i8, i32 }>", "{ i8, i32 }"),
        ir.replace("305419896 }>", "305419896 }"),
    ] {
        assert!(parser::parse(&bad).is_err());
    }
}
