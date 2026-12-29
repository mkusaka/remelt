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
