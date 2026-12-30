#![forbid(unsafe_code)]
use remelt::{interpreter, opt, parser};

const SOURCE: &str = r#"
@tab.rel = private unnamed_addr constant [3 x i32] [i32 trunc (i64 sub (i64 ptrtoint (ptr @a to i64), i64 ptrtoint (ptr @tab.rel to i64)) to i32), i32 trunc (i64 sub (i64 ptrtoint (ptr @b to i64), i64 ptrtoint (ptr @tab.rel to i64)) to i32), i32 trunc (i64 sub (i64 ptrtoint (ptr @a to i64), i64 ptrtoint (ptr @tab.rel to i64)) to i32)], align 4
@a = private constant i8 19
@b = private constant i8 241
declare ptr @llvm.load.relative.i64(ptr, i64)
define i8 @read_entry(i64 %offset) {
    %p = call ptr @llvm.load.relative.i64(ptr @tab.rel, i64 %offset)
    %v = load i8, ptr %p
    ret i8 %v
}
"#;

#[test]
fn byte_offsets_resolve_forward_and_duplicate_targets() {
    let mut m = parser::parse(SOURCE).unwrap();
    assert_eq!(m.globals, vec![vec![19], vec![241]]);
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut m);
            opt::narrow_unsigned(&mut m);
            opt::fold(&mut m);
        }
        for (offset, expected) in [(0, 19), (4, 241), (8, 19)] {
            assert_eq!(
                interpreter::run(&m, "read_entry", &[offset], 500),
                Ok(expected)
            );
        }
        for offset in [1, 2, 3, 5, 9, 12, 1 << 32, u64::MAX - 3, u64::MAX] {
            assert!(interpreter::run(&m, "read_entry", &[offset], 500).is_err());
        }
    }
}

#[test]
fn private_relocations_cannot_escape_the_lookup() {
    for tail in [
        "@leak = private constant ptr @tab.rel",
        "define ptr @base() {\n ret ptr @tab.rel\n}",
        "define i32 @raw() {\n %v = load i32, ptr @tab.rel\n ret i32 %v\n}",
        "define ptr @indexed() {\n ret ptr getelementptr (i8, ptr @tab.rel, i64 4)\n}",
        "define void @tab.rel() {\n ret void\n}",
        "@tab.rel = private constant i8 0",
        "declare ptr @llvm.load.relative.i64(ptr, i64)",
    ] {
        assert!(parser::parse(&format!("{SOURCE}{tail}")).is_err(), "{tail}");
    }
    for (before, after) in [
        ("private unnamed_addr", "internal unnamed_addr"),
        ("private unnamed_addr", "private"),
        ("[3 x i32]", "[2 x i32]"),
        ("[3 x i32]", "[0 x i32]"),
        ("[3 x i32]", "[257 x i32]"),
        ("ptr @tab.rel to", "ptr @b to"),
        ("ptr @a to", "ptr @unknown to"),
        ("ptr @b to", "ptr @read_entry to"),
        ("ptr @b to", "ptr @tab.rel to"),
        ("@b = private constant", "@b = internal global"),
        ("i64 sub", "i64 add"),
        ("call ptr", "call fastcc ptr"),
        ("call ptr", "call i64"),
        ("ptr @tab.rel, i64", "ptr @a, i64"),
        ("ptr @tab.rel, i64", "ptr @tab.rel, i32"),
        ("declare ptr", "declare i64"),
        ("declare ptr @llvm.load.relative.i64(ptr, i64)", ""),
    ] {
        assert!(
            parser::parse(&SOURCE.replace(before, after)).is_err(),
            "{after}"
        );
    }
}
