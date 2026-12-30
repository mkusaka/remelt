#![forbid(unsafe_code)]

//! Use the exact LLVM text consumed by Remelt as the native compiler input.
use remelt::{codegen, interpreter, opt, parser};
use std::{env, fs, path::PathBuf, process::Command};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn checked(cmd: &mut Command) -> Vec<u8> {
    let result = cmd
        .output()
        .expect("install clang, rustc and a system linker");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    result.stdout
}

#[test]
fn clang_native_interpreter_and_emitted_rust_agree() {
    let path = env::temp_dir().join(format!("remelt-clang-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let fixture = Fixture(path);
    let dir = &fixture.0;
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    fs::write(
        dir.join("scalar.c"),
        r#"
        #include <stdlib.h>
        __attribute__((noinline)) unsigned step(unsigned x, unsigned i) {
            return (x * 13u + i) ^ (x >> 3);
        }
        __attribute__((noinline)) int signs(float x, double y) {
            return (int)__builtin_copysign((double)__builtin_fabsf(x) + 1.0, y);
        }
        unsigned calculate(unsigned x) {
            unsigned acc = x + 1;
            for (unsigned i=0; i<(x & 15u); ++i) acc = step(acc,i);
            unsigned d = abs((int)(x & 65535u) - 32768);
            acc ^= (unsigned)signs((int)(x & 65535u) - 32768, (int)(x >> 16) - 32768);
            acc ^= (unsigned)signs((int)(x & 32767u), (int)(x >> 16));
            return acc ^ __builtin_bswap32(x) ^ __builtin_popcount(x)
                ^ __builtin_clz(x | 1u) ^ __builtin_ctz(x | 0x80000000u) ^ d;
        }
    "#,
    )
    .unwrap();
    fs::write(
        dir.join("driver.c"),
        r#"
        #include <stdio.h>
        unsigned calculate(unsigned x);
        int main(void) {
            for (unsigned i=0; i<256; ++i) printf("%u\n",calculate(i * 2654435761u));
        }
    "#,
    )
    .unwrap();
    let native = dir.join(format!("native{}", env::consts::EXE_SUFFIX));
    let emitted = dir.join(format!("emitted{}", env::consts::EXE_SUFFIX));
    for level in ["-O0", "-O1", "-O2", "-O3"] {
        checked(Command::new(&clang).current_dir(dir).args([
            level,
            "-S",
            "-emit-llvm",
            "scalar.c",
            "-o",
            "scalar.ll",
        ]));
        let mut cc = Command::new(&clang);
        if cfg!(target_os = "linux") {
            cc.arg("-fuse-ld=mold");
        }
        checked(
            cc.current_dir(dir)
                .args(["scalar.ll", "driver.c", "-o"])
                .arg(&native),
        );
        let expected = checked(&mut Command::new(&native));
        let mut module =
            parser::parse(&fs::read_to_string(dir.join("scalar.ll")).unwrap()).unwrap();
        for optimize in [false, true] {
            if optimize {
                opt::fold(&mut module);
            }
            let mut out = String::new();
            for i in 0..256u32 {
                let x = i.wrapping_mul(2654435761);
                let value = interpreter::run(&module, "calculate", &[x.into()], 10000).unwrap();
                out.push_str(&format!("{value}\n"));
            }
            assert_eq!(
                out.as_bytes(),
                expected,
                "interpreter {level} optimized={optimize}"
            );
        }
        let mut rust = codegen::generate(&module).unwrap();
        rust.push_str(
            r#"
            fn main() {
                for i in 0..256u32 {
                    let x=i.wrapping_mul(2654435761);
                    println!("{}",run("calculate",&[x.into()],10000).unwrap());
                }
            }
        "#,
        );
        fs::write(dir.join("translated.rs"), rust).unwrap();
        let mut rc = Command::new("rustc");
        if cfg!(target_os = "linux") {
            rc.args(["-C", "link-arg=-fuse-ld=mold"]);
        }
        checked(
            rc.current_dir(dir)
                .args(["--edition=2024", "-Dwarnings", "translated.rs", "-o"])
                .arg(&emitted),
        );
        assert_eq!(
            checked(&mut Command::new(&emitted)),
            expected,
            "generated code {level}"
        );
    }
}
