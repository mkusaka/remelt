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

#[test]
fn scalar_memory_preserves_raw_payloads() {
    use std::{env, fmt::Write, fs, process::Command};

    let mut ir = String::new();
    let mut cases = Vec::new();
    for (ty, width, inf) in [
        ("float", 32, 0x7f80_0000u64),
        ("double", 64, 0x7ff0_0000_0000_0000),
    ] {
        let name = format!("roundtrip{width}");
        writeln!(
            ir,
            "@slot{width} = internal global {ty} zeroinitializer
             define i{width} @{name}(i{width} %x) {{
               %stack = alloca [9 x i8], align 8
               %ptr = getelementptr i8, ptr %stack, i64 1
               %v = bitcast i{width} %x to {ty}
               store {ty} %v, ptr @slot{width}
               %u = load {ty}, ptr @slot{width}
               store {ty} %u, ptr %ptr, align 1
               %w = load {ty}, ptr %ptr, align 1
               %bits = bitcast {ty} %w to i{width}
               ret i{width} %bits
             }}"
        )
        .unwrap();
        let sign = 1u64 << (width - 1);
        for bits in [0, 1, inf - 1, inf, inf + 0x42, sign - 1] {
            for x in [bits, bits | sign] {
                cases.push((name.clone(), x));
            }
        }
    }
    let mut module = parser::parse(&ir).unwrap();
    let dir = env::temp_dir().join(format!("remelt-float-memory-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut module);
            opt::fold(&mut module);
            opt::narrow_unsigned(&mut module);
        }
        for (name, bits) in &cases {
            assert_eq!(interpreter::run(&module, name, &[*bits], 100), Ok(*bits));
        }
        let mut rust = codegen::generate(&module).unwrap();
        writeln!(
            rust,
            "fn main() {{ for (name, bits) in {cases:?} {{
                assert_eq!(run(name, &[bits], 100), Ok(bits));
            }} }}"
        )
        .unwrap();
        fs::write(dir.join("memory.rs"), rust).unwrap();
        let mut compiler = Command::new("rustc");
        if cfg!(target_os = "linux") {
            compiler.args(["-C", "link-arg=-fuse-ld=mold"]);
        }
        let exe = dir.join(format!("memory{optimized}{}", env::consts::EXE_SUFFIX));
        let built = compiler
            .args(["--edition=2024", "-Dwarnings", "-Funsafe-code", "-O"])
            .arg(dir.join("memory.rs"))
            .arg("-o")
            .arg(&exe)
            .status()
            .unwrap();
        assert!(built.success());
        assert!(Command::new(exe).status().unwrap().success());
    }
    fs::remove_dir_all(dir).unwrap();
}
