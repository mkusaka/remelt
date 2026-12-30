#![forbid(unsafe_code)]

use remelt::{codegen, interpreter, opt, parser};

#[test]
fn nonnegative_unsigned_conversion_matches_signed_conversion() {
    let mut module = parser::parse(
        "define double @wide(i32 %x) {
            %r = uitofp nneg i32 %x to double
            ret double %r
        }
        define float @rounded(i32 %x) {
            %r = uitofp nneg i32 %x to float
            ret float %r
        }",
    )
    .unwrap();
    for fold in [false, true] {
        if fold {
            opt::fold(&mut module);
        }
        codegen::generate(&module).unwrap();
        for x in [
            0,
            1,
            16_777_215,
            16_777_216,
            16_777_217,
            16_777_219,
            i32::MAX,
        ] {
            let args = [x as u64];
            let wide = interpreter::run(&module, "wide", &args, 2).unwrap();
            let rounded = interpreter::run(&module, "rounded", &args, 2).unwrap();
            assert_eq!(wide, f64::from(x).to_bits());
            assert_eq!(rounded, u64::from((x as f32).to_bits()));
        }
    }
}

#[test]
fn unsigned_conversion_flag_is_not_a_general_cast_modifier() {
    for op in ["sitofp nneg", "uitofp nneg nneg"] {
        let ir = format!("define float @f(i32 %x) {{\n%r = {op} i32 %x to float\nret float %r\n}}");
        assert!(parser::parse(&ir).is_err(), "{op}");
    }
}
