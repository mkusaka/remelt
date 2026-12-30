#![forbid(unsafe_code)]
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
//! SysV C record passing with hidden return storage and callee-owned copies.
use remelt::{Inst, codegen, interpreter, opt, parser};
use std::{env, fs, path::PathBuf, process::Command};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Scratch {
    fn run(&self, command: &mut Command) -> Vec<u8> {
        let r = command.current_dir(&self.0).output().unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        r.stdout
    }
}

const GUEST: &str = r#"
typedef struct { double x; double y; double z; } Triple;
__attribute__((noinline)) Triple shift(Triple a, double x) {
    a.x += x;
    a.y = a.z;
    return a;
}
double probe(double x) {
    Triple a = {1.0, 2.0, 3.0};
    Triple b = shift(a, x);
    return a.x + b.x + b.y;
}
"#;

#[test]
fn clang_records_are_copied_before_the_callee_writes() {
    let w = Scratch(env::temp_dir().join(format!("remelt-struct-{}", std::process::id())));
    fs::create_dir(&w.0).unwrap();
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    fs::write(w.0.join("records.c"), GUEST).unwrap();
    fs::write(
        w.0.join("driver.c"),
        r#"
#include <stdio.h>
double probe(double x);
int main(void) {
    for(int i=-128;i<128;i++) {
        double x = probe(i * 0.25);
        fwrite(&x, sizeof x, 1, stdout);
    }
}
"#,
    )
    .unwrap();
    for level in ["-O0", "-O2"] {
        w.run(Command::new(&clang).args([
            level,
            "-fno-vectorize",
            "-fno-slp-vectorize",
            "-S",
            "-emit-llvm",
            "records.c",
            "-o",
            "records.ll",
        ]));
        w.run(Command::new(&clang).args(["records.ll", "driver.c", "-o", "native"]));
        let expected = w.run(&mut Command::new(w.0.join("native")));
        assert_eq!(expected.len(), 256 * 8);
        let text = fs::read_to_string(w.0.join("records.ll")).unwrap();
        assert!(text.contains("byval(") && text.contains("sret("));
        let mut m = parser::parse(&text).unwrap();
        let shift = m.functions.iter().find(|f| f.name == "shift").unwrap();
        assert!(matches!(shift.blocks[0][0], Inst::Alloca(_, 24)));
        assert!(matches!(shift.blocks[0][1], Inst::Copy(..)));
        if level == "-O2" {
            opt::promote(&mut m);
            opt::narrow_unsigned(&mut m);
            opt::fold(&mut m);
        }
        for (i, &result) in (-128..128).zip(expected.as_chunks::<8>().0) {
            let x = (f64::from(i) * 0.25).to_bits();
            let value = interpreter::run(&m, "probe", &[x], 10000).unwrap();
            assert_eq!(value.to_le_bytes(), result);
        }
        let mut client = codegen::generate(&m).unwrap();
        client.push_str(
            r#"
fn main() {
    use std::io::Write;
    for i in -128..128 {
        let x = (f64::from(i)*0.25).to_bits();
        let bits = run("probe",&[x],10000).unwrap();
        std::io::stdout().write_all(&bits.to_le_bytes()).unwrap();
    }
}
"#,
        );
        fs::write(w.0.join("client.rs"), client).unwrap();
        w.run(Command::new("rustc").args([
            "--edition=2024",
            "-Funsafe-code",
            "-C",
            "link-arg=-fuse-ld=mold",
            "client.rs",
        ]));
        assert_eq!(w.run(&mut Command::new(w.0.join("client"))), expected);
    }
}

#[test]
fn record_conventions_participate_in_dispatch() {
    let ir = r#"
target triple = "x86_64-pc-linux-gnu"
%R = type { i64, i64, i64 }
%S = type { i64, i64, i64 }
define void @write(ptr byval(%R) %v) {
  store i64 3, ptr %v
  ret void
}
define void @alias(ptr %v) {
  store i64 7, ptr %v
  ret void
}
define i64 @trial(ptr %src) {
  %fn = select i1 true, ptr @write, ptr @alias
  call void %fn(ptr byval(%R) %src)
  %v = load i64, ptr %src
  ret i64 %v
}
"#;
    let check = |s: &str, n: usize| {
        let m = parser::parse(s).unwrap();
        interpreter::run_with_buffer(&m, "trial", &mut vec![1; n], &[], 1000)
    };
    assert_eq!(check(ir, 24), Ok(0x0101010101010101));
    assert!(check(ir, 23).is_err());
    assert!(check(&ir.replace("true", "false"), 24).is_err());
    let direct = ir.replace("call void %fn", "call void @write");
    assert_eq!(check(&direct, 24), Ok(0x0101010101010101));
    for bad in [
        direct.replace("byval(%R) %src", "%src"),
        direct.replace("byval(%R) %src", "byval(%S) %src"),
        direct.replace("byval(%R)", "byval(%Missing)"),
        direct.replace("byval(%R) %src", "sret(%R) %src"),
        direct.replace("x86_64-pc-linux-gnu", "x86_64-pc-windows-msvc"),
        direct.replace("ptr byval", "i64 byval"),
        direct.replace("i64 @trial(ptr %src)", "i64 @trial(ptr sret(%R) %src)"),
    ] {
        assert!(parser::parse(&bad).is_err());
    }
}

#[test]
fn unchanged_client_relinks_with_numeric_record_exports() {
    let w = Scratch(env::temp_dir().join(format!("remelt-struct-client-{}", std::process::id())));
    fs::create_dir(&w.0).unwrap();
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    fs::write(
        w.0.join("api.h"),
        r#"
#ifndef API_H
#define API_H
typedef struct { double x, y, z; } Triple;
struct Sample { unsigned long id; double weight; float value; int delta; };
Triple shift(Triple, double);
Triple combine(Triple, const double *, double *);
struct Sample make_sample(unsigned long, double);
double measure(struct Sample);
#endif
"#,
    )
    .unwrap();
    fs::write(
        w.0.join("records.c"),
        r#"
#include "api.h"
Triple shift(Triple v, double x) { v.x += x; v.y = v.z; return v; }
Triple combine(Triple v, const double *input, double *output) {
    *output += v.x;
    v.z += *input;
    return v;
}
struct Sample make_sample(unsigned long id, double x) {
    struct Sample s = {id, x, 1.5f, -3};
    return s;
}
double measure(struct Sample s) { return s.id + s.weight + s.value + s.delta; }
"#,
    )
    .unwrap();
    fs::write(
        w.0.join("client.c"),
        r#"
#include "api.h"
#include <assert.h>
int main(void) {
    Triple v = { 1, 2, 3 };
    for (unsigned i=0; i<256; i++) {
        Triple u = shift(v, i);
        assert(v.x == 1 && v.y == 2 && u.x == 1+i && u.y == 3 && u.z == 3);
        double extra = i;
        Triple mixed = combine(v, &extra, &extra);
        assert(extra == i+1 && mixed.z == i+4);
        struct Sample s = make_sample(i, i*0.25);
        assert(s.id == i && s.weight == i*0.25 && s.value == 1.5f && s.delta == -3);
        assert(measure(s) == 1.25*i - 1.5);
    }
}
"#,
    )
    .unwrap();
    fs::write(
        w.0.join("profile.json"),
        r#"{"shift":{},"measure":{},"make_sample":{},"combine":{"bytes":{"1":8,"2":8}}}"#,
    )
    .unwrap();
    w.run(Command::new(&clang).args(["-std=c11", "-O2", "-c", "client.c", "-o", "client.o"]));
    w.run(Command::new(&clang).args(["-O0", "-S", "-emit-llvm", "records.c", "-o", "records.ll"]));
    w.run(Command::new(&clang).args(["-fuse-ld=mold", "client.o", "records.ll", "-o", "native"]));
    w.run(&mut Command::new(w.0.join("native")));
    w.run(Command::new(env!("CARGO_BIN_EXE_remelt")).args([
        "emit",
        "records.ll",
        "--emit",
        "c-abi",
        "-o",
        "package",
    ]));
    let api = fs::read_to_string(w.0.join("api.h")).unwrap();
    for bad in [
        "unsigned long x, y, z",
        "double x, y",
        "double x, y; void *z",
    ] {
        fs::write(w.0.join("bad.h"), api.replace("double x, y, z", bad)).unwrap();
        assert!(
            !Command::new("python3")
                .current_dir(&w.0)
                .args(["package/bindings.py", "bad.h", "profile.json", "--clang"])
                .arg(&clang)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    for extra in [None, Some("--object")] {
        w.run(
            Command::new("python3")
                .args(["package/bindings.py", "api.h", "profile.json", "--clang"])
                .arg(&clang)
                .args(extra),
        );
    }
    w.run(Command::new("python3").arg("package/build.py"));
    for files in [
        vec!["client.o", "package/remelt_bindings.o"],
        vec!["-I.", "-include", "package/remelt_bindings.h", "client.c"],
    ] {
        w.run(
            Command::new(&clang)
                .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-fuse-ld=mold"])
                .args(files)
                .args([
                    "package/libremelt.a",
                    "-pthread",
                    "-ldl",
                    "-lm",
                    "-o",
                    "bound",
                ]),
        );
        w.run(&mut Command::new(w.0.join("bound")));
    }
}
