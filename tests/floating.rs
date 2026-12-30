#![forbid(unsafe_code)]
//! Use native Clang as the oracle for finite floating-point bit patterns.
use remelt::{codegen, interpreter, opt, parser};
use std::{env, fmt::Write, fs, process::Command};

#[test]
fn native_float_bits_match_both_engines() {
    let tmp = env::temp_dir().join(format!("remelt-floating-{}", std::process::id()));
    fs::create_dir(&tmp).unwrap();
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    let run = |cmd: &mut Command| {
        let out = cmd.current_dir(&tmp).output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    fs::write(
        tmp.join("float.c"),
        r#"
 static float factor = 1.25f;
 static double step = 0.125;
 float adjust(float x, float y) {
    return x < y ? x * factor + y : x / 3.0f - y;
 }
 double scale(double x, int n) {
    return (double)((float)x) - (double)n * step;
 }
 "#,
    )
    .unwrap();
    fs::write(
        tmp.join("driver.c"),
        r#"
 #include <stdio.h>
 float adjust(float, float);
 double scale(double, int);
 int main(void){
   for(int i=-256;i<=256;i++){
     union { float f; unsigned u; } a = {adjust(i*0.25f,2.75f)};
     union { double f; unsigned long long u; } b = {scale(i/11.0,i)};
     printf("%u %llu\n",a.u,b.u);
   }
 }
 "#,
    )
    .unwrap();
    for level in ["-O0", "-O2"] {
        run(Command::new(&clang).args([
            level,
            "-ffp-contract=off",
            "-S",
            "-emit-llvm",
            "float.c",
            "-o",
            "float.ll",
        ]));
        let mut cc = Command::new(&clang);
        if cfg!(target_os = "linux") {
            cc.arg("-fuse-ld=mold");
        }
        run(cc.args(["driver.c", "float.ll", "-o", "reference"]));
        let native = run(&mut Command::new(tmp.join("reference")));
        let mut m = parser::parse(&fs::read_to_string(tmp.join("float.ll")).unwrap()).unwrap();
        opt::promote(&mut m);
        opt::fold(&mut m);
        let mut observed = String::new();
        for i in -256i32..=256 {
            let a = interpreter::run(
                &m,
                "adjust",
                &[
                    u64::from((i as f32 * 0.25).to_bits()),
                    u64::from(2.75f32.to_bits()),
                ],
                500,
            )
            .unwrap();
            let b = interpreter::run(
                &m,
                "scale",
                &[(f64::from(i) / 11.0).to_bits(), i as u64],
                500,
            )
            .unwrap();
            writeln!(observed, "{a} {b}").unwrap();
        }
        assert_eq!(observed.as_bytes(), native);
        let mut rust = codegen::generate(&m).unwrap();
        rust.push_str(r#"
    fn main(){
        for i in -256i32..=256{
            let a=run("adjust",&[u64::from((i as f32*0.25).to_bits()),u64::from(2.75f32.to_bits())],500).unwrap();
            let b=run("scale",&[(f64::from(i)/11.0).to_bits(),i as u64],500).unwrap();
            println!("{a} {b}");
        }
    }
    "#);
        fs::write(tmp.join("float.rs"), rust).unwrap();
        let mut rustc = Command::new("rustc");
        if cfg!(target_os = "linux") {
            rustc.args(["-C", "link-arg=-fuse-ld=mold"]);
        }
        run(rustc.args([
            "--edition=2024",
            "-Dwarnings",
            "-O",
            "float.rs",
            "-o",
            "translated",
        ]));
        assert_eq!(run(&mut Command::new(tmp.join("translated"))), native);
    }
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn unchanged_rounding_builtins_match_clang() {
    let tmp = env::temp_dir().join(format!("remelt-rounding-{}", std::process::id()));
    fs::create_dir(&tmp).unwrap();
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    let run = |cmd: &mut Command| {
        let out = cmd.current_dir(&tmp).output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    let mut source = String::new();
    let mut driver = String::from("#include <stdio.h>\n#include <stdint.h>\n#include <string.h>\n");
    let mut calls = String::new();
    let mut cases = Vec::new();
    for (ty, width, suffix) in [("float", 32, "f"), ("double", 64, "")] {
        for op in ["sqrt", "floor", "ceil", "trunc", "round", "roundeven"] {
            let name = format!("test_{op}{width}");
            writeln!(
                source,
                "{ty} {name}({ty} x) {{ return __builtin_{op}{suffix}(x); }}"
            )
            .unwrap();
            writeln!(driver, "{ty} {name}({ty});").unwrap();
            let start = if op == "sqrt" { 0 } else { -129 };
            writeln!(calls,"for(int i={start}; i<=129; i++) {{ {ty} r={name}(i*0.25); uint{width}_t bits; memcpy(&bits,&r,sizeof r); printf(\"%llu\\n\",(unsigned long long)bits); }}").unwrap();
            for i in start..=129 {
                let x = f64::from(i) * 0.25;
                cases.push((
                    name.clone(),
                    if width == 32 {
                        u64::from((x as f32).to_bits())
                    } else {
                        x.to_bits()
                    },
                ));
            }
        }
    }
    fs::write(tmp.join("ops.c"), source).unwrap();
    fs::write(
        tmp.join("driver.c"),
        format!("{driver}int main(void){{\n{calls}}}\n"),
    )
    .unwrap();
    for level in ["-O0", "-O2"] {
        run(Command::new(&clang).args([
            level,
            "-fno-math-errno",
            "-S",
            "-emit-llvm",
            "ops.c",
            "-o",
            "ops.ll",
        ]));
        let mut cc = Command::new(&clang);
        if cfg!(target_os = "linux") {
            cc.arg("-fuse-ld=mold");
        }
        run(cc.args(["driver.c", "ops.ll", "-lm", "-o", "native"]));
        let reference = run(&mut Command::new(tmp.join("native")));
        let mut m = parser::parse(&fs::read_to_string(tmp.join("ops.ll")).unwrap()).unwrap();
        for optimized in [false, true] {
            if optimized {
                opt::promote(&mut m);
                opt::fold(&mut m);
            }
            let mut output = String::new();
            for (name, word) in &cases {
                let result = interpreter::run(&m, name, &[*word], 500).unwrap();
                writeln!(output, "{result}").unwrap();
            }
            assert_eq!(String::from_utf8_lossy(&reference), output);
        }
    }
    fs::remove_dir_all(tmp).unwrap();
}

#[cfg(target_endian = "little")]
#[test]
fn unchanged_clang_float_vectors_match_native_bytes() {
    let dir = env::temp_dir().join(format!("remelt-lanes-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let run = |cmd: &mut Command| {
        let result = cmd.current_dir(&dir).output().unwrap();
        assert!(
            result.status.success(),
            "{cmd:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    };
    fs::write(dir.join("lanes.c"), include_str!("lanes.c")).unwrap();
    fs::write(
        dir.join("driver.c"),
        r#"
#include <stdio.h>
typedef float Four __attribute__((vector_size(16)));
typedef double Two __attribute__((vector_size(16)));
void transform(Four *);
void fused(Four *);
void conversions(Four *);
void ratios(Two *);
void to_integers(Four *);
int main(void) {
    for(int k=-256;k<256;k++) {
        Four f[2]={{k/8.f, -k, -0.f, k*3.f},{-3.5f, k/16.f, k, 1.f}};
        Two d[2]={{k/8., -k}, {3., k-0.5}};
        fwrite(f,1,32,stdout);
        transform(f);
        fwrite(f,1,32,stdout);
        fwrite(f,1,32,stdout);
        fused(f);
        fwrite(f,1,32,stdout);
        fwrite(f,1,32,stdout);
        conversions(f);
        fwrite(f,1,32,stdout);
        fwrite(d,1,32,stdout);
        ratios(d);
        fwrite(d,1,32,stdout);
        Four cast[2]={{k/7.f, -k, -0.f, k*3.25f},{-0.75f, k+256.f, k*k, 1.f}};
        fwrite(cast,1,32,stdout);
        to_integers(cast);
        fwrite(cast,1,32,stdout);
    }
}
"#,
    )
    .unwrap();
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    for level in ["-O0", "-O2"] {
        run(Command::new(&clang).args([
            level,
            "-ffp-contract=off",
            "-S",
            "-emit-llvm",
            "lanes.c",
            "-o",
            "lanes.ll",
        ]));
        let mut cc = Command::new(&clang);
        if cfg!(target_os = "linux") {
            cc.arg("-fuse-ld=mold");
        }
        let oracle = run(cc.args(["driver.c", "lanes.ll", "-lm", "-o", "reference"]));
        assert!(oracle.is_empty());
        let records = run(&mut Command::new(dir.join("reference")));
        assert_eq!(records.len(), 2560 * 64);
        fs::write(dir.join("records"), &records).unwrap();
        let mut m = parser::parse(&fs::read_to_string(dir.join("lanes.ll")).unwrap()).unwrap();
        for optimized in [false, true] {
            if optimized {
                opt::promote(&mut m);
                opt::fold(&mut m);
                opt::narrow_unsigned(&mut m);
            }
            for (i, row) in records.as_chunks::<64>().0.iter().enumerate() {
                let name = ["transform", "fused", "conversions", "ratios", "to_integers"][i % 5];
                let mut bytes = row[..32].to_vec();
                interpreter::run_with_buffer(&m, name, &mut bytes, &[], 1000).unwrap();
                assert_eq!(bytes, &row[32..], "{level} {name} record {i}");
            }
            let mut rust = codegen::generate(&m).unwrap();
            rust.push_str(
                r#"
fn main() {
    for (i,row) in include_bytes!("records").chunks_exact(64).enumerate() {
        let name=["transform","fused","conversions","ratios","to_integers"][i%5];
        let mut data=row[..32].to_vec();
        run_with_buffer(name,&mut data,&[],1000).unwrap();
        assert_eq!(data,&row[32..],"record {i}");
    }
}
"#,
            );
            fs::write(dir.join("lanes.rs"), rust).unwrap();
            let mut rc = Command::new("rustc");
            if cfg!(target_os = "linux") {
                rc.args(["-C", "link-arg=-fuse-ld=mold"]);
            }
            run(rc.args(["--edition=2024", "-Funsafe-code", "-Dwarnings", "lanes.rs"]));
            run(&mut Command::new(dir.join("lanes")));
        }
    }
    fs::remove_dir_all(dir).unwrap();
}
