#![forbid(unsafe_code)]

use remelt::{codegen, interpreter, opt, parser};

#[test]
fn float_sign_operations_preserve_raw_payloads() {
    for (ty, width, snan) in [
        ("float", 32, 0x7f80_0042u64),
        ("double", 64, 0x7ff0_0000_0000_0042),
    ] {
        let ir = format!(
            "define {ty} @absolute({ty} %x) {{
                %a = call {ty} @llvm.fabs.f{width}({ty} %x)
                ret {ty} %a
            }}
            define {ty} @copy({ty} %x, {ty} %y) {{
                %b = call {ty} @llvm.copysign.f{width}({ty} %x, {ty} %y)
                ret {ty} %b
            }}"
        );
        let mut module = parser::parse(&ir).unwrap();
        let sign = 1u64 << (width - 1);
        let data = [0, 1, snan - 0x42, snan, sign - 1];
        for fold in [false, true] {
            if fold {
                opt::fold(&mut module);
            }
            codegen::generate(&module).unwrap();
            for bits in data {
                for x in [bits, bits | sign] {
                    let abs = interpreter::run(&module, "absolute", &[x], 100).unwrap();
                    assert_eq!(abs, bits);
                    for y in [0, sign, snan, snan | sign] {
                        let r = interpreter::run(&module, "copy", &[x, y], 100).unwrap();
                        assert_eq!(r, bits | (y & sign));
                    }
                }
            }
        }
    }
}

#[test]
fn sign_operations_require_exact_signatures() {
    for call in [
        "float @llvm.fabs.f64(float %x)",
        "float @llvm.fabs.f32(float %x, float %x)",
        "float @llvm.copysign.f32(float %x)",
        "float @llvm.copysign.f32(float %x, double 1.0)",
        "fastcc float @llvm.copysign.f32(float %x, float %x)",
    ] {
        let ir = format!("define float @f(float %x) {{\n %r = call {call}\n ret float %r\n}}");
        assert!(parser::parse(&ir).is_err(), "{call}");
    }
}

#[test]
fn rounding_requires_matching_precision_and_default_fp() {
    for bad in [
        "float @llvm.round.f64(float %x)",
        "float @llvm.ceil.f32(i32 1)",
        "float @llvm.trunc.f32(float %x, float %x)",
        "float @llvm.roundeven.v2f32(float %x)",
        "fast float @llvm.sqrt.f32(float %x)",
        "fastcc float @llvm.floor.f32(float %x)",
    ] {
        assert!(
            parser::parse(&format!(
                "define float @test(float %x) {{\n %r = call {bad}\n ret float %r\n}}"
            ))
            .is_err(),
            "{bad}"
        );
    }
}
