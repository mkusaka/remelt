#![forbid(unsafe_code)]

use remelt::{interpreter, opt, parser};

const TABLE: &str = r#"
$table = comdat any
@table = linkonce_odr dso_local unnamed_addr constant { [4 x ptr] } { [4 x ptr] [ptr null, ptr null, ptr @plus, ptr @minus] }, comdat, align 8
define i32 @plus(i32 %x) {
  %y = add i32 %x, 5
  ret i32 %y
}
define i32 @minus(i32 %x) {
  %y = sub i32 %x, 5
  ret i32 %y
}
define i32 @lookup(i64 %index) {
  %p = getelementptr ptr, ptr getelementptr inbounds inrange(-16, 16) (i8, ptr @table, i64 16), i64 %index
  %target = load ptr, ptr %p
  %result = call i32 %target(i32 27)
  ret i32 %result
}
"#;

#[test]
fn checked_table_slots_remain_guest_function_tokens() {
    let mut module = parser::parse(TABLE).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut module);
            opt::fold(&mut module);
        }
        let run = |i| interpreter::run(&module, "lookup", &[i], 1000);
        assert_eq!(run(0), Ok(32));
        assert_eq!(run(1), Ok(22));
        assert!(run(2).is_err());
        assert!(run(u64::MAX).is_err());
    }
    let different_signature = TABLE.replace(
        "define i32 @minus(i32 %x)",
        "define i32 @minus(i32 %x, i32 %extra)",
    );
    let module = parser::parse(&different_signature).unwrap();
    assert!(interpreter::run(&module, "lookup", &[1], 1000).is_err());
}

#[test]
fn address_points_must_span_a_whole_immutable_allocation() {
    for (from, to) in [
        ("-16, 16", "-15, 16"),
        ("-16, 16", "-16, 15"),
        ("-16, 16", "-16, 17"),
        ("-16, 16", "-16, 0"),
        ("-16, 16", "-16, 9223372036854775807"),
        ("i64 16)", "i64 -9223372036854775808)"),
        ("i64 16)", "i32 16)"),
        ("i8, ptr @table", "i16, ptr @table"),
        ("i8, ptr @table", "i8, ptr @unknown"),
        ("inbounds inrange", "inrange"),
        ("comdat any", "comdat exactmatch"),
        ("comdat, align", "comdat, comdat, align"),
        ("linkonce_odr dso_local", "linkonce_odr"),
        ("ptr @minus]", "ptr @unresolved]"),
    ] {
        let ir = TABLE.replace(from, to);
        assert_ne!(ir, TABLE);
        assert!(parser::parse(&ir).is_err(), "{to}");
    }
    let mutable = TABLE
        .replace(
            "linkonce_odr dso_local unnamed_addr constant",
            "internal global",
        )
        .replace(", comdat, align", ", align");
    assert!(
        parser::parse(&mutable)
            .unwrap_err()
            .contains("expected constant inrange base")
    );
}
