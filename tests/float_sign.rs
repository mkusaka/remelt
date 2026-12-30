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

#[test]
fn vector_copy_sign_keeps_lane_order_and_payloads() {
    for (ty, w, nan) in [
        ("float", 32, 0x7f80_0042u64),
        ("double", 64, 0x7ff0_0000_0000_0042),
    ] {
        let v = format!("<2 x {ty}>");
        let ir = format!(
            "define i{w} @probe(i{w} %a, i{w} %b, i32 %lane) {{
  %x = bitcast i{w} %a to {ty}
  %y = bitcast i{w} %b to {ty}
  %one = insertelement {v} poison, {ty} %x, i32 0
  %two = insertelement {v} %one, {ty} %y, i32 1
  %rev = shufflevector {v} %two, {v} poison, <2 x i32> <i32 1, i32 0>
  %z = call {v} @llvm.copysign.v2f{w}({v} %two, {v} %rev)
  %out = extractelement {v} %z, i32 %lane
  %bits = bitcast {ty} %out to i{w}
  ret i{w} %bits
}}"
        );
        for bad in [
            ir.replace("copysign.v2", "copysign.v4"),
            ir.replace(&format!(", {v} %rev"), ""),
            ir.replace(&format!("{v} %rev"), "i32 1"),
        ] {
            assert!(parser::parse(&bad).is_err());
        }
        let mut m = parser::parse(&ir).unwrap();
        let sign = 1u64 << (w - 1);
        for optimized in [false, true] {
            if optimized {
                opt::promote(&mut m);
                opt::fold(&mut m);
            }
            codegen::generate(&m).unwrap();
            for x in [0, 1, nan, nan - 0x42, sign - 1] {
                for y in [sign, sign + 1, sign + nan] {
                    assert_eq!(interpreter::run(&m, "probe", &[x, y, 0], 100), Ok(x | sign));
                    assert_eq!(interpreter::run(&m, "probe", &[x, y, 1], 100), Ok(y ^ sign));
                }
            }
        }
    }
}

#[test]
fn missing_vector_sign_operands_only_poison_their_own_lanes() {
    let v = "<2 x float>";
    let complete = "<float -1.0, float 1.0>";
    let partial = "<float 1.0, float poison>";
    for (kind, args, bits) in [
        ("fabs", format!("{v} {partial}"), 0x3f80_0000),
        (
            "copysign",
            format!("{v} {partial}, {v} {complete}"),
            0xbf80_0000,
        ),
        (
            "copysign",
            format!("{v} {complete}, {v} {partial}"),
            0x3f80_0000,
        ),
    ] {
        let ir = format!(
            "define i32 @probe(i32 %i) {{
  %v = call {v} @llvm.{kind}.v2f32({args})
  %lane = extractelement {v} %v, i32 %i
  %bits = bitcast float %lane to i32
  ret i32 %bits
}}"
        );
        let mut m = parser::parse(&ir).unwrap();
        for optimized in [false, true] {
            if optimized {
                opt::promote(&mut m);
                opt::fold(&mut m);
            }
            assert_eq!(interpreter::run(&m, "probe", &[0], 100), Ok(bits));
            assert!(interpreter::run(&m, "probe", &[1], 100).is_err());
            codegen::generate(&m).unwrap();
        }
    }
}
