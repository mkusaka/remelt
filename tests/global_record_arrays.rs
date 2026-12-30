#![forbid(unsafe_code)]

use remelt::{codegen, interpreter, parser};

const TABLE: &str = r#"
target datalayout = "e-p:64:64-i64:64"
%code = type { i8, i8, i16 }
%other = type { i8, i8, i16 }
@codes = internal constant [3 x %code] [%code { i8 96, i8 7, i16 0 }, %code zeroinitializer, %code { i8 19, i8 5, i16 -2 }], align 16
define i16 @lookup(i64 %i) {
  %p = getelementptr inbounds [3 x %code], ptr @codes, i64 0, i64 %i, i32 2
  %v = load i16, ptr %p, align 2
  ret i16 %v
}
"#;

#[test]
fn record_constants_use_the_named_array_stride() {
    let module = parser::parse(TABLE).unwrap();
    assert_eq!(
        module.globals[0],
        [96, 7, 0, 0, 0, 0, 0, 0, 19, 5, 254, 255]
    );
    for (index, value) in [(0, 0), (1, 0), (2, 65534)] {
        assert_eq!(
            interpreter::run(&module, "lookup", &[index], 100),
            Ok(value)
        );
    }
    assert!(interpreter::run(&module, "lookup", &[3], 100).is_err());
    codegen::generate(&module).unwrap();
}

#[test]
fn record_arrays_keep_interior_and_tail_padding() {
    let ir = r#"
target datalayout = "e-p:64:64-i64:64"
%row = type { i8, i32, i8 }
@rows = private constant [2 x %row] [%row { i8 1, i32 2, i8 3 }, %row { i8 4, i32 5, i8 6 }]
@blank = internal global [2 x %row] zeroinitializer
define i32 @read() {
  %p = getelementptr [2 x %row], ptr @rows, i64 0, i64 1, i32 1
  %v = load i32, ptr %p
  ret i32 %v
}
"#;
    let m = parser::parse(ir).unwrap();
    assert_eq!(
        m.globals[0],
        [
            1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 4, 0, 0, 0, 5, 0, 0, 0, 6, 0, 0, 0
        ]
    );
    assert_eq!(m.writable[0], [0; 24]);
    assert_eq!(interpreter::run(&m, "read", &[], 100), Ok(5));
}

#[test]
fn record_arrays_reject_bad_elements_and_sizes() {
    for (from, to) in [
        ("%code zeroinitializer", "%other zeroinitializer"),
        ("%code zeroinitializer", "%code { i8 0, i8 0, i32 0 }"),
        ("%code zeroinitializer, ", ""),
        (
            "%code zeroinitializer",
            "%code zeroinitializer, %code zeroinitializer",
        ),
        ("[3 x %code]", "[3 x %unknown]"),
    ] {
        let bad = TABLE.replacen(from, to, 1);
        assert!(parser::parse(&bad).unwrap_err().contains("global:"), "{to}");
    }
    for count in ["0", "262145", "18446744073709551615"] {
        let ir = format!("@a = internal constant [{count} x %code] zeroinitializer\n{TABLE}");
        assert!(
            parser::parse(&ir).unwrap_err().contains("global:"),
            "{count}"
        );
    }
}

#[test]
fn literal_and_named_constant_fields_keep_declared_extents() {
    let text = r#"
%Named = type { i8, [2 x i16], i32 }
@first = internal constant { ptr, i32, [4 x i8] } { ptr @values, i32 7, [4 x i8] zeroinitializer }
@values = internal constant %Named { i8 1, [2 x i16] [i16 9, i16 42], i32 123 }
define i16 @read() {
  %base = load ptr, ptr @first
  %item = getelementptr %Named, ptr %base, i32 0, i32 1, i64 1
  %value = load i16, ptr %item
  ret i16 %value
}
"#;
    let module = parser::parse(text).unwrap();
    assert_eq!(module.globals[0].len(), 16);
    assert_eq!(&module.globals[0][8..], &[7, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(module.globals[1], [1, 0, 9, 0, 42, 0, 0, 0, 123, 0, 0, 0]);
    assert_eq!(remelt::interpreter::run(&module, "read", &[], 100), Ok(42));
    for replacement in [
        "[2 x i16] zeroinitializer",
        "[5 x i8] zeroinitializer",
        "[4 x i8] [i8 1]",
    ] {
        assert!(parser::parse(&text.replace("[4 x i8] zeroinitializer", replacement)).is_err());
    }
    for bad in ["[0 x i8]", "[18446744073709551615 x i64]"] {
        assert!(parser::parse(&text.replace("[4 x i8]", bad)).is_err());
    }
}

#[test]
fn numeric_arrays_preserve_float_payloads_and_row_types() {
    let ir = r#"
target datalayout = "e-p:64:64-i64:64"
@a = private constant [2 x [2 x float]] [[2 x float] [float -0.0, float 0x7FF8000020000000], [2 x float] zeroinitializer], align 4
@b = private constant [1 x double] [double 0xFFF0000000000000], align 8
define i64 @packed() {
  %v = load i64, ptr @a, align 4
  ret i64 %v
}
define i64 @bits() {
  %v = load i64, ptr @b
  ret i64 %v
}
"#;
    let m = parser::parse(ir).unwrap();
    assert_eq!(
        interpreter::run(&m, "packed", &[], 50),
        Ok(0x7fc0000180000000)
    );
    assert_eq!(
        interpreter::run(&m, "bits", &[], 50),
        Ok(f64::NEG_INFINITY.to_bits())
    );
    for bad in [
        ir.replace("float -0.0", "i32 0"),
        ir.replace("[2 x float] zeroinitializer", "[2 x i32] zeroinitializer"),
        ir.replace("float -0.0", "float 0.1"),
        ir.replace("0x7FF8000020000000", "0x7FF8000020000001"),
    ] {
        assert!(parser::parse(&bad).is_err());
    }
}
