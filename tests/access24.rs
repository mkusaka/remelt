#![forbid(unsafe_code)]

use remelt::{interpreter, opt, parser};

const ACCESS: &str = r#"
@bytes = private constant [3 x i8] [i8 120, i8 86, i8 52]
define i24 @constant() {
  %v = load i24, ptr @bytes, align 1
  ret i24 %v
}
define i24 @roundtrip(ptr %p, i32 %x) {
  %v = trunc i32 %x to i24
  store i24 %v, ptr %p, align 1
  %r = load i24, ptr %p, align 1
  ret i24 %r
}
define i32 @padding() {
  %p = alloca i32, align 4
  store i24 -1, ptr %p, align 4
  %r = load i32, ptr %p, align 4
  ret i32 %r
}
"#;

#[test]
fn scalar_access_touches_exactly_three_bytes() {
    let mut module = parser::parse(ACCESS).unwrap();
    for _ in 0..2 {
        assert_eq!(
            interpreter::run(&module, "constant", &[], 100),
            Ok(0x345678)
        );
        assert!(
            interpreter::run(&module, "padding", &[], 100)
                .unwrap_err()
                .contains("uninitialized")
        );
        let mut data = [0xa5; 4];
        for x in [0u32, 1, 0x7fffff, 0x800000, 0xffffff, 0x12345678, u32::MAX] {
            let result =
                interpreter::run_with_buffer(&module, "roundtrip", &mut data, &[u64::from(x)], 100);
            assert_eq!(result, Ok(u64::from(x & 0xffffff)));
            assert_eq!(&data[..3], &x.to_le_bytes()[..3]);
            assert_eq!(data[3], 0xa5);
        }
        let mut short = [7, 9];
        assert!(interpreter::run_with_buffer(&module, "roundtrip", &mut short, &[0], 100).is_err());
        assert_eq!(short, [7, 9]);
        opt::promote(&mut module);
        opt::fold(&mut module);
    }
}

#[test]
fn scalar_access_does_not_define_array_stride_or_atomic_width() {
    for line in [
        "%p = alloca i24",
        "%p = alloca [2 x i24]",
        "%p = getelementptr i24, ptr %arg, i64 1",
        "%p = load atomic i24, ptr %arg acquire, align 4",
        "store atomic i24 0, ptr %arg release, align 4",
        "%p = load i23, ptr %arg",
        "store i25 0, ptr %arg",
    ] {
        let text = format!("define void @bad(ptr %arg) {{\n{line}\nret void\n}}");
        assert!(parser::parse(&text).is_err(), "{line}");
    }
}
