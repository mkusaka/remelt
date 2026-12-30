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

#[test]
fn nonnegative_float_rounding_matches_native_signed_casts() {
    let path = env::temp_dir().join(format!("remelt-casts-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let fixture = Fixture(path);
    let dir = &fixture.0;
    // Exercise both tie directions and adjacent inputs at every inexact exponent.
    let mut cases = vec![0, 1, i32::MAX as u64, i64::MAX as u64];
    for precision in [24, 53] {
        for e in precision..63 {
            let spacing = 1u64 << (e + 1 - precision);
            for k in [0, 1] {
                let tie = (1u64 << e) + k * spacing + spacing / 2;
                cases.extend([tie - 1, tie, tie + 1]);
            }
        }
    }
    cases.sort_unstable();
    cases.dedup();
    let words: Vec<_> = cases.iter().map(u64::to_string).collect();
    let values = words.join(",");
    // A separate signed C conversion supplies the oracle. Compare raw bits
    // so formatting and decimal conversion cannot hide one-ulp differences.
    let driver = r#"
        #include <stdint.h>
        #include <stdio.h>
        #include <string.h>
        static volatile int64_t values[] = { INPUTS };
        int main(void) {
            for (unsigned i = 0; i < sizeof(values) / sizeof(values[0]); ++i) {
                int64_t x = values[i];
                int32_t small = (int32_t)(x & INT32_MAX);
                float a = small, b = x;
                double c = small, d = x;
                uint32_t ab, bb;
                uint64_t cb, db;
                memcpy(&ab, &a, sizeof ab);
                memcpy(&bb, &b, sizeof bb);
                memcpy(&cb, &c, sizeof cb);
                memcpy(&db, &d, sizeof db);
                printf("%u %u %llu %llu ", (unsigned)ab, (unsigned)bb,
                       (unsigned long long)cb, (unsigned long long)db);
            }
        }
    "#;
    fs::write(dir.join("casts.c"), driver.replace("INPUTS", &values)).unwrap();
    let native = dir.join(format!("native{}", env::consts::EXE_SUFFIX));
    let mut cc = Command::new(env::var_os("CLANG").unwrap_or_else(|| "clang".into()));
    if cfg!(target_os = "linux") {
        cc.arg("-fuse-ld=mold");
    }
    cc.current_dir(dir).args(["-O2", "casts.c", "-o"]);
    checked(cc.arg(&native));
    let expected = checked(&mut Command::new(&native));
    let mut module = parser::parse(
        "define float @a(i32 %x) {
            %r = uitofp nneg i32 %x to float
            ret float %r
        }
        define float @b(i64 %x) {
            %r = uitofp nneg i64 %x to float
            ret float %r
        }
        define double @c(i32 %x) {
            %r = uitofp nneg i32 %x to double
            ret double %r
        }
        define double @d(i64 %x) {
            %r = uitofp nneg i64 %x to double
            ret double %r
        }",
    )
    .unwrap();
    let main = r#"
        fn main() {
            for x in [INPUTS] {
                let small = x & 0x7fff_ffffu64;
                print!("{} {} {} {} ", run("a", &[small], 2).unwrap(), run("b", &[x], 2).unwrap(),
                       run("c", &[small], 2).unwrap(), run("d", &[x], 2).unwrap());
            }
        }
    "#;
    for fold in [false, true] {
        if fold {
            opt::promote(&mut module);
            opt::fold(&mut module);
        }
        let mut rust = codegen::generate(&module).unwrap();
        rust.push_str(&main.replace("INPUTS", &values));
        fs::write(dir.join("casts.rs"), rust).unwrap();
        let emitted = dir.join(format!("casts-rust{}", env::consts::EXE_SUFFIX));
        let mut rc = Command::new("rustc");
        if cfg!(target_os = "linux") {
            rc.args(["-C", "link-arg=-fuse-ld=mold"]);
        }
        checked(
            rc.current_dir(dir)
                .args(["--edition=2024", "-Dwarnings", "casts.rs", "-o"])
                .arg(&emitted),
        );
        let actual = checked(&mut Command::new(&emitted));
        assert_eq!(actual, expected, "signed conversion reference, fold={fold}");
    }
}

#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
#[test]
fn asm_goto_branches_match_the_native_module() {
    let path = env::temp_dir().join(format!("remelt-callbr-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let fixture = Fixture(path);
    let dir = &fixture.0;
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    fs::write(
        dir.join("goto.c"),
        r#"
        int neq(int x) {
            asm goto ("testl %0, %0; jne %l1" : : "r"(x) : "cc" : jump);
            return 1;
        jump: return 2;
        }
        int eq(int x) {
            asm goto ("testl %0, %0; je %l1" : : "r"(x) : "cc" : jump);
            return 4;
        jump: return 8;
        }
        int fall(void) {
            asm goto ("" : : : : jump);
            return 16;
        jump: return 32;
        }
        int always(void) {
            asm goto ("jmp %l0" : : : : jump);
            return 64;
        jump: return 128;
        }
        int probe(int x) { return neq(x) + eq(x) + fall() + always(); }
    "#,
    )
    .unwrap();
    fs::write(
        dir.join("driver.c"),
        r#"
        #include <stdio.h>
        int probe(int);
        int main(void) {
            for (unsigned i=0; i<256; i++) printf("%d\n", probe((int)(i*2654435761u)));
        }
    "#,
    )
    .unwrap();
    for level in ["-O0", "-O1", "-O2", "-O3", "-Os", "-Oz"] {
        checked(Command::new(&clang).current_dir(dir).args([
            level,
            "-S",
            "-emit-llvm",
            "goto.c",
            "-o",
            "goto.ll",
        ]));
        let ir = fs::read_to_string(dir.join("goto.ll")).unwrap();
        assert!(ir.contains("callbr void asm"));
        for (a, b) in [
            ("testl", "addl"),
            ("r,!i", "m,!i"),
            ("!i,", "!i,~{memory},"),
            ("x86_64-", "aarch64-"),
        ] {
            assert!(ir.contains(a));
            assert!(parser::parse(&ir.replace(a, b)).is_err());
        }
        checked(Command::new(&clang).current_dir(dir).args([
            "-fuse-ld=mold",
            "goto.ll",
            "driver.c",
            "-o",
            "native",
        ]));
        let native = checked(&mut Command::new(dir.join("native")));
        let mut module = parser::parse(&ir).unwrap();
        for optimize in [false, true] {
            if optimize {
                opt::promote(&mut module);
                opt::narrow_unsigned(&mut module);
                opt::fold(&mut module);
            }
            let mut result = String::new();
            for i in 0..256u32 {
                let x = u64::from(i.wrapping_mul(2654435761));
                let value = interpreter::run(&module, "probe", &[x], 500).unwrap();
                result.push_str(&format!("{value}\n"));
            }
            assert_eq!(native, result.as_bytes());
            let mut source = codegen::generate(&module).unwrap();
            source.push_str(
                r#"
                fn main() {
                    for i in 0..256u32 {
                        let x=u64::from(i.wrapping_mul(2654435761));
                        println!("{}",run("probe",&[x],500).unwrap());
                    }
                }
            "#,
            );
            fs::write(dir.join("translated.rs"), source).unwrap();
            checked(Command::new("rustc").current_dir(dir).args([
                "--edition=2024",
                "-Dwarnings",
                "-C",
                "link-arg=-fuse-ld=mold",
                "translated.rs",
                "-o",
                "translated",
            ]));
            assert_eq!(native, checked(&mut Command::new(dir.join("translated"))));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn nested_variable_arrays_compare_at_each_optimization_level() {
    let path = env::temp_dir().join(format!("remelt-vla-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let fixture = Fixture(path);
    let dir = &fixture.0;
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    fs::write(
        dir.join("arrays.c"),
        concat!(
            include_str!("nested_vla.c"),
            "\n",
            include_str!("indexed.c")
        ),
    )
    .unwrap();
    fs::write(
        dir.join("driver.c"),
        r#"
#include <stdio.h>
int arrays(int,int);
unsigned long lanes(unsigned long, unsigned char, unsigned char, unsigned char);
int main(void) {
    for(int n=1;n<=24;n++)
        for(int x=0;x<8;x++) printf("%d %lu\n",arrays(n,x),lanes(0x0123456789abcdefUL,n,x,n+97));
}
"#,
    )
    .unwrap();
    for level in ["-O0", "-O1", "-O2", "-O3", "-Os", "-Oz"] {
        checked(Command::new(&clang).current_dir(dir).args([
            level,
            "-S",
            "-emit-llvm",
            "arrays.c",
            "-o",
            "arrays.ll",
        ]));
        let ir = fs::read_to_string(dir.join("arrays.ll")).unwrap();
        if level == "-O0" {
            assert!(ir.contains("@llvm.stacksave") && ir.contains("@llvm.stackrestore"));
        }
        checked(Command::new(&clang).current_dir(dir).args([
            "-fuse-ld=mold",
            "arrays.ll",
            "driver.c",
            "-o",
            "native",
        ]));
        let native = checked(&mut Command::new(dir.join("native")));
        let mut module = parser::parse(&ir).unwrap_or_else(|e| panic!("{level}: {e}"));
        for optimize in [false, true] {
            if optimize {
                opt::promote(&mut module);
                opt::narrow_unsigned(&mut module);
                opt::fold(&mut module);
            }
            let mut result = String::new();
            for n in 1..=24 {
                for x in 0..8 {
                    let v = interpreter::run(&module, "arrays", &[n, x], 100000).unwrap();
                    let y = interpreter::run(
                        &module,
                        "lanes",
                        &[0x0123456789abcdef, n, x, n + 97],
                        100000,
                    )
                    .unwrap();
                    result.push_str(&format!("{v} {y}\n"));
                }
            }
            assert_eq!(native, result.as_bytes(), "{level}");
            let mut rust = codegen::generate(&module).unwrap();
            rust.push_str(
                r#"
fn main() {
    for n in 1..=24 {
        for x in 0..8 {
            println!("{} {}",run("arrays",&[n,x],100000).unwrap(),run("lanes",&[0x0123456789abcdef,n,x,n+97],100000).unwrap());
        }
    }
}
"#,
            );
            fs::write(dir.join("consumer.rs"), rust).unwrap();
            checked(Command::new("rustc").current_dir(dir).args([
                "--edition=2024",
                "-Dwarnings",
                "-C",
                "link-arg=-fuse-ld=mold",
                "consumer.rs",
                "-o",
                "consumer",
            ]));
            assert_eq!(native, checked(&mut Command::new(dir.join("consumer"))));
        }
    }
}
