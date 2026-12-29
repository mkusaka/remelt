#![forbid(unsafe_code)]
use remelt::{interpreter::run, opt, parser::parse};

#[test]
fn promotion_preserves_values_and_fuel() {
    let text = "define i8 @f(i8 %x) {
 %p = alloca i8
 store i8 %x, ptr %p
 %a = load i8, ptr %p
 %k = mul i8 99, 4
 %b = add i8 %a, %k
 store i8 %b, ptr %p
 %c = load i8, ptr %p
 ret i8 %c
 }";
    let m = parse(text).unwrap();
    let mut n = m.clone();
    assert_eq!(opt::promote(&mut n), 5);
    assert_eq!(opt::fold(&mut n), 1);
    for x in 0..256 {
        for fuel in 0..=9 {
            assert_eq!(run(&m, "f", &[x], fuel), run(&n, "f", &[x], fuel));
        }
    }
}
#[test]
fn preserve_traps_and_escaping_slots() {
    for text in [
        "define ptr @f() {\n %p = alloca i8\n ret ptr %p\n}",
        "define i8 @f() {\n %p = alloca i8\n %a = load i8, ptr %p\n ret i8 %a\n}",
        "define i8 @f() {\n %a = udiv i8 5, 0\n ret i8 %a\n}",
    ] {
        let mut m = parse(text).unwrap();
        assert_eq!(opt::promote(&mut m) + opt::fold(&mut m), 0);
    }
}

#[test]
fn range_folding_respects_thresholds_and_signedness() {
    for (op, threshold, expected) in [
        ("ult", 16, 1),
        ("ule", 16, 1),
        ("ugt", 16, 1),
        ("uge", 16, 1),
        ("eq", 16, 1),
        ("ne", 16, 1),
        ("ult", 15, 0),
        ("slt", 255, 0),
    ] {
        let source = format!(
            "define i1 @f(i8 %x) {{
            %m = and i8 %x, 15
            %c = icmp {op} i8 %m, {threshold}
            ret i1 %c
        }}"
        );
        let m = parse(&source).unwrap();
        let mut n = m.clone();
        assert_eq!(opt::narrow_unsigned(&mut n), expected);
        for x in 0..=255 {
            for fuel in [2, 3] {
                assert_eq!(run(&m, "f", &[x], fuel), run(&n, "f", &[x], fuel));
            }
        }
    }
}

#[test]
fn range_producers_include_extensions_and_truncations() {
    let source = "define i1 @f(i64 %x) {
      %n = trunc i64 %x to i8
      %e = zext i8 %n to i32
      %c = icmp ult i32 %e, 256
      ret i1 %c
    }";
    let mut m = parse(source).unwrap();
    assert_eq!(opt::narrow_unsigned(&mut m), 1);
    assert_eq!(run(&m, "f", &[u64::MAX], 4), Ok(1));
}
