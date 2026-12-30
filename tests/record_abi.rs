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
typedef struct { int n; double x; } Pair;
__attribute__((noinline)) Pair step(Pair p, int k) {
    p.n += k;
    p.x += k;
    return p;
}
__attribute__((noinline)) Pair alternate(Pair p, int k) {
    p.n -= k;
    p.x -= k;
    return p;
}
double probe(double x) {
    Triple a = {1.0, 2.0, 3.0};
    Triple b = shift(a, x);
    Pair initial = { -7, 1.5 };
    Pair first = step(initial, (int)x);
    Pair (*op)(Pair, int) = x < 0 ? alternate : step;
    Pair second = op(first, 3);
    return a.x + b.x + b.y + first.n + second.x;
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
        assert!(text.contains("ret { i32, double }"));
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
typedef struct { int id; double weight; short delta; } Padded;
Padded adjust(Padded, int);
typedef struct { int x; unsigned y; } Counter;
Counter change(Counter, int);
typedef struct { signed char x; unsigned char y; } Tiny;
typedef struct { short x; unsigned short y; } Half;
Tiny pass_tiny(Tiny);
Half pass_half(Half);
typedef struct { int n; double x; } Pair;
Pair step(Pair, int);
double magnitude(Pair);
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
Pair step(Pair p, int k) { p.n += k; p.x += k; return p; }
double magnitude(Pair p) { return p.n + p.x; }
double measure(struct Sample s) { return s.id + s.weight + s.value + s.delta; }
Tiny pass_tiny(Tiny t) { return t; }
Half pass_half(Half t) { return t; }
Counter change(Counter v, int k) { v.x += k; v.y += 42u; return v; }
Padded adjust(Padded v, int k) {
    v.id += k;
    v.weight *= 2;
    v.delta -= 1;
    return v;
}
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
        Pair p = { (int)i - 150, i * 0.5 };
        Pair q = step(p, -7);
        assert(q.n == p.n - 7 && q.x == p.x - 7);
        assert(magnitude(q) == q.n + q.x);
        Triple u = shift(v, i);
        assert(v.x == 1 && v.y == 2 && u.x == 1+i && u.y == 3 && u.z == 3);
        double extra = i;
        Triple mixed = combine(v, &extra, &extra);
        assert(extra == i+1 && mixed.z == i+4);
        struct Sample s = make_sample(i, i*0.25);
        assert(s.id == i && s.weight == i*0.25 && s.value == 1.5f && s.delta == -3);
        assert(measure(s) == 1.25*i - 1.5);
        Tiny tiny = { (signed char)((int)i - 128), (unsigned char)(255-i) };
        Tiny a = pass_tiny(tiny);
        assert(a.x == tiny.x && a.y == tiny.y);
        Half half = { (short)((int)i - 32768), (unsigned short)(65535-i) };
        Half b = pass_half(half);
        assert(b.x == half.x && b.y == half.y);
        Counter c = { (int)i - 255, 0xffffffffu - i };
        Counter changed = change(c, -17);
        assert(changed.x == (int)i - 272 && changed.y == 41u-i);
        Padded input = { (int)i, i*0.5, -3 };
        Padded output = adjust(input, -17);
        assert(output.id == (int)i - 17 && output.weight == i && output.delta == -4);
        assert(input.id == (int)i && input.delta == -3);
    }
}
"#,
    )
    .unwrap();
    fs::write(
        w.0.join("profile.json"),
        r#"{"pass_tiny":{},"pass_half":{},"change":{},"adjust":{"padding":"zero"},"step":{},"magnitude":{},"shift":{},"measure":{},"make_sample":{},"combine":{"bytes":{"1":8,"2":8}}}"#,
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
    for profile in [
        r#"{"adjust":{}}"#,
        r#"{"adjust":{"padding":"copy"}}"#,
        r#"{"shift":{"padding":"zero"}}"#,
    ] {
        fs::write(w.0.join("bad.json"), profile).unwrap();
        assert!(
            !Command::new("python3")
                .current_dir(&w.0)
                .args(["package/bindings.py", "api.h", "bad.json", "--clang"])
                .arg(&clang)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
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

#[test]
fn register_pair_checks_type_and_reuses_call_storage() {
    let ir = r#"
target triple = "x86_64-pc-linux-gnu"
define { double, i32 } @pair(i32 %v) {
  %agg = insertvalue { double, i32 } { double 2.0, i32 0 }, i32 %v, 1
  ret { double, i32 } %agg
}
define i32 @read(ptr %output) {
  %first = call { double, i32 } @pair(i32 42)
  %second = call { double, i32 } @pair(i32 13)
  store { double, i32 } %first, ptr %output, align 8
  %copy = load { double, i32 }, ptr %output, align 8
  %a = extractvalue { double, i32 } %copy, 1
  %b = extractvalue { double, i32 } %second, 1
  %v = sub i32 %a, %b
  ret i32 %v
}
"#;
    let m = parser::parse(ir).unwrap();
    let allocas = m.functions[1].blocks[0]
        .iter()
        .filter(|op| matches!(op, Inst::Alloca(_, 16)))
        .count();
    assert_eq!(allocas, 1);
    let through_pointer = ir.replace(
        "%second = call { double, i32 } @pair(i32 13)",
        "%fn = select i1 true, ptr @pair, ptr @read\n  %second = call { double, i32 } %fn(i32 13)",
    );
    for (source, valid) in [
        (through_pointer.clone(), true),
        (through_pointer.replace("true", "false"), false),
    ] {
        let indirect = parser::parse(&source).unwrap();
        let result = interpreter::run_with_buffer(&indirect, "read", &mut [0; 16], &[], 1000);
        if valid {
            assert_eq!(result, Ok(29));
        } else {
            assert!(result.is_err());
        }
    }
    let ignored = ir.replace(
        "  %second =",
        "  call { double, i32 } @pair(i32 0)\n  %second =",
    );
    let discard = parser::parse(&ignored).unwrap();
    assert_eq!(
        interpreter::run_with_buffer(&discard, "read", &mut [0; 16], &[], 1000),
        Ok(29)
    );
    let mut data = [0xcc; 16];
    assert_eq!(
        interpreter::run_with_buffer(&m, "read", &mut data, &[], 1000),
        Ok(29)
    );
    assert_eq!(&data[..8], &2f64.to_le_bytes());
    assert_eq!(&data[8..12], &42u32.to_le_bytes());
    assert!(interpreter::run_with_buffer(&m, "read", &mut data[..11], &[], 1000).is_err());
    for bad in [
        ir.replace("ret { double, i32 } %agg", "ret void"),
        ir.replace("call { double, i32 }", "call { i64, i32 }"),
        ir.replace("i32 42", "i64 42"),
        ir.replace("ret { double, i32 } %agg", "ret { double, i32 } poison"),
        ir.replace("x86_64-pc-linux-gnu", "aarch64-pc-linux-gnu"),
        ir.replace(
            "%first = call { double, i32 } @pair(i32 42)",
            "call void @pair(ptr %output, i32 42)",
        ),
    ] {
        assert!(parser::parse(&bad).is_err());
    }
}

#[test]
fn clang_rejects_packed_integer_vector_and_spilled_register_substitutions() {
    let w =
        Scratch(env::temp_dir().join(format!("remelt-register-profile-{}", std::process::id())));
    fs::create_dir(&w.0).unwrap();
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    fs::write(
        w.0.join("split.ll"),
        r#"
target triple = "x86_64-pc-linux-gnu"
define i32 @packed(i32 %a, i32 %b) {
  ret i32 %a
}
define float @lanes(float %a, float %b) {
  ret float %a
}
define double @spilled(i64 %a, i64 %b, i64 %c, i64 %d, i64 %e, i64 %f, i32 %g, double %h) {
  ret double %h
}
"#,
    )
    .unwrap();
    fs::write(
        w.0.join("api.h"),
        r#"
struct Packed { int x, y; };
struct Lanes { float x, y; };
struct Mixed { int x; double y; };
int packed(struct Packed);
float lanes(struct Lanes);
double spilled(long, long, long, long, long, long, struct Mixed);
"#,
    )
    .unwrap();
    w.run(
        Command::new(env!("CARGO_BIN_EXE_remelt"))
            .args(["emit", "split.ll", "--emit", "c-abi", "-o", "package"]),
    );
    for name in ["packed", "lanes", "spilled"] {
        fs::write(w.0.join("profile.json"), format!(r#"{{"{name}":{{}}}}"#)).unwrap();
        for extra in [None, Some("--object")] {
            let rejected = Command::new("python3")
                .current_dir(&w.0)
                .args(["package/bindings.py", "api.h", "profile.json", "--clang"])
                .arg(&clang)
                .args(extra)
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&rejected.stderr);
            assert!(
                !rejected.status.success() && stderr.contains("Clang calling convention differs"),
                "{name}: {stderr}"
            );
        }
    }
    assert!(!w.0.join("package/remelt_bindings.o").exists());
    assert!(!w.0.join("package/remelt_bindings.h").exists());
}

#[test]
fn pair_fast_path_preserves_fuel_traps_padding_and_span_checks() {
    let w = Scratch(env::temp_dir().join(format!("remelt-pair-output-{}", std::process::id())));
    fs::create_dir(&w.0).unwrap();
    let ir = r#"
target triple = "x86_64-pc-linux-gnu"
@constant = private constant [5 x i8] zeroinitializer
@state = internal global i32 7
define { i64, i64 } @split(i64 %n, i64 %d) {
  %q = sdiv i64 %n, %d
  %r = srem i64 %n, %d
  %a = insertvalue { i64, i64 } poison, i64 %q, 0
  %b = insertvalue { i64, i64 } %a, i64 %r, 1
  ret { i64, i64 } %b
}
define { i32, double } @mixed(i32 %n, double %v) {
  %a = insertvalue { i32, double } poison, i32 %n, 0
  %b = insertvalue { i32, double } %a, double %v, 1
  ret { i32, double } %b
}
define { i32, double } @with_load() {
  %n = load i32, ptr @state
  %a = insertvalue { i32, double } { i32 0, double 1.0 }, i32 %n, 0
  ret { i32, double } %a
}
"#;
    fs::write(w.0.join("pairs.ll"), ir).unwrap();
    w.run(
        Command::new(env!("CARGO_BIN_EXE_remelt"))
            .args(["emit", "pairs.ll", "--emit", "c-abi", "-o", "package"]),
    );
    let mut source = fs::read_to_string(w.0.join("package/lib.rs")).unwrap();
    assert!(source.contains("fn remelt_pair_0(") && source.contains("fn remelt_pair_1("));
    assert!(!source.contains("fn remelt_pair_2("));
    source.push_str(
        r#"
fn main() {
    let base = 1u64 << 32;
    for (n,d) in [(0u64,0u64),(31,7),(1<<63,u64::MAX),(u64::MAX,2),(31,0)] {
        for fuel in 0..60 {
            let args = [base,n,d];
            let span = RemeltWireSpan { token:base, extent:16 };
            for (entry, fast) in [("split",remelt_pair_0 as fn(&mut [u8],[u64;3],u64)->Trap<u64>),
                                  ("mixed",remelt_pair_1)] {
                let mut original = [0xa5;16];
                let mut optimized = original;
                let expected = remelt_run_spans::<false>(entry,&mut original,&args,&[span],fuel);
                let got = fast(&mut optimized,args,fuel);
                assert_eq!((got,optimized),(expected,original));
            }
        }
    }
    for size in (0..=17).chain([4096, 16, 1]) {
        let id = remelt_bridge_new_export(size);
        assert_ne!(id, 0);
        assert_eq!(remelt_bridge_size_export(id),size);
        for offset in 0..size {
            assert_eq!(remelt_bridge_read_export(id,offset),0);
            assert_eq!(remelt_bridge_write_export(id,offset,0xef),0);
        }
        assert_eq!(remelt_bridge_read_export(id,size),-1);
        assert_eq!(remelt_bridge_write_export(id,size,1),2);
        assert_eq!(remelt_bridge_free_export(id),0);
        assert_eq!(remelt_bridge_size_export(id),u64::MAX);
    }
    for (size, token, extent) in [(16,base,16), (17,base+1,17), (16,base+1,16),
                                    (16,base,16|(1<<63)), (16,0,0), (16,base,15)] {
        let descriptor = RemeltWireSpan { token, extent };
        let mut expected = vec![0;size];
        let reference = remelt_run_spans::<false>("split",&mut expected,&[token,31,7],
                                                    &[descriptor],100);
        let id = remelt_bridge_new_export(size as u64);
        let got = remelt_bridge_0_span(100,id,descriptor,31,7);
        assert_eq!(got.status,if reference.is_ok(){0}else{2});
        assert_eq!(remelt_stage(id, |bytes| Some(bytes.to_vec())),Some(expected));
        assert_eq!(remelt_bridge_free_export(id),0);
    }
}
"#,
    );
    fs::write(w.0.join("client.rs"), source).unwrap();
    w.run(Command::new("rustc").args([
        "--edition=2024",
        "-Funsafe-code",
        "-C",
        "link-arg=-fuse-ld=mold",
        "client.rs",
    ]));
    w.run(&mut Command::new(w.0.join("client")));
    w.run(Command::new(env!("CARGO_BIN_EXE_remelt")).args([
        "emit",
        "pairs.ll",
        "-o",
        "ordinary.rs",
    ]));
    let mut ordinary = fs::read_to_string(w.0.join("ordinary.rs")).unwrap();
    assert!(ordinary.contains("return remelt_pair_0(bytes,"));
    ordinary.push_str(
        r#"
fn check<const POS:usize>(entry:&str, scalar:&[u64], fuel:u64, size:usize) {
    let mut original = vec![0xa5;size];
    let mut optimized = original.clone();
    let expected = with_buffer(&mut original,scalar,fuel,|m,all|{
        if POS != 0 { position_buffer(all, POS)?; }
        execute(entry,all,m)
    }).map_err(String::from);
    let got = run_with_buffer_at::<POS>(entry,&mut optimized,scalar,fuel);
    assert_eq!((got,optimized),(expected,original));
}
fn main() {
    for args in [[0,0],[31,7],[1<<63,u64::MAX],[u64::MAX,2]] {
        for fuel in 0..60 {
            for entry in ["split","mixed"] {
                check::<0>(entry,&args,fuel,16);
                check::<0>(entry,&args,fuel,15);
                check::<0>(entry,&args,fuel,17);
                check::<0>(entry,&args[..1],fuel,16);
                check::<1>(entry,&args,fuel,16);
            }
        }
    }
}
"#,
    );
    fs::write(w.0.join("ordinary.rs"), ordinary).unwrap();
    w.run(Command::new("rustc").args([
        "--edition=2024",
        "-Funsafe-code",
        "-C",
        "link-arg=-fuse-ld=mold",
        "ordinary.rs",
    ]));
    w.run(&mut Command::new(w.0.join("ordinary")));
}

#[test]
fn fast_pair_calling_conventions_match_native_llvm() {
    let ir = r#"target triple = "x86_64-pc-linux-gnu"
define fastcc { i64, i64 } @split(i64 %x) {
    %hi = xor i64 %x, -1
    %a = insertvalue { i64, i64 } poison, i64 %x, 0
    %b = insertvalue { i64, i64 } %a, i64 %hi, 1
    ret { i64, i64 } %b
}
define { i64, i64 } @plain(i64 %x) {
    %r = tail call fastcc { i64, i64 } @split(i64 %x)
    ret { i64, i64 } %r
}
define i64 @probe(i64 %x) {
    %fn = select i1 true, ptr @split, ptr @plain
    %a = call ccc { i64, i64 } @plain(i64 %x)
    %b = call fastcc { i64, i64 } %fn(i64 13)
    %u = extractvalue { i64, i64 } %a, 1
    %v = extractvalue { i64, i64 } %b, 0
    %r = add i64 %u, %v
    ret i64 %r
}"#;
    let exports = parser::abi_signatures(ir).unwrap();
    assert!(exports[0].is_none());
    assert_eq!(exports[1].as_ref().unwrap().pointers, [0]);
    assert!(exports[2].as_ref().unwrap().pointers.is_empty());

    let w = Scratch(env::temp_dir().join(format!("remelt-fast-pair-{}", std::process::id())));
    fs::create_dir(&w.0).unwrap();
    fs::write(w.0.join("pair.ll"), ir).unwrap();
    fs::write(
        w.0.join("driver.c"),
        r#"
#include <inttypes.h>
#include <stdio.h>
uint64_t probe(uint64_t);
int main(void) {
    for (int i=-16; i<=16; i++) printf("%" PRIu64 "\n",probe((uint64_t)i));
}
"#,
    )
    .unwrap();
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    w.run(Command::new(clang).args(["pair.ll", "driver.c", "-o", "native"]));
    let expected = w.run(&mut Command::new(w.0.join("native")));
    let mut m = parser::parse(ir).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut m);
            opt::narrow_unsigned(&mut m);
            opt::fold(&mut m);
        }
        for (n, line) in (-16i64..=16).zip(std::str::from_utf8(&expected).unwrap().lines()) {
            assert_eq!(
                interpreter::run(&m, "probe", &[n as u64], 500),
                Ok(line.parse().unwrap())
            );
        }
        let mut source = codegen::generate(&m).unwrap();
        source.push_str(
            r#"fn main(){
            for i in -16i64..=16 {println!("{}",run("probe",&[i as u64],500).unwrap());}
        }"#,
        );
        fs::write(w.0.join("check.rs"), source).unwrap();
        w.run(Command::new("rustc").args([
            "--edition=2024",
            "-Funsafe-code",
            "-C",
            "link-arg=-fuse-ld=mold",
            "check.rs",
        ]));
        assert_eq!(w.run(&mut Command::new(w.0.join("check"))), expected);
    }
    for bad in [
        ir.replace("tail call fastcc", "tail call"),
        ir.replace("call ccc", "call fastcc"),
        ir.replace("define fastcc", "define"),
    ] {
        assert!(parser::parse(&bad).is_err());
    }
    for bad in [
        ir.replace("select i1 true", "select i1 false"),
        ir.replace("call fastcc { i64, i64 } %fn", "call { i64, i64 } %fn"),
    ] {
        let m = parser::parse(&bad).unwrap();
        assert!(interpreter::run(&m, "probe", &[7], 500).is_err());
    }
}

#[test]
fn hints_validate_operands_without_touching_memory() {
    let ir = r#"define i64 @probe(ptr %p, i64 %n) {
    call void @llvm.prefetch.p0(ptr %p, i32 0, i32 3, i32 1)
    tail call void @llvm.experimental.noalias.scope.decl(metadata !42)
    ret i64 %n
}"#;
    let m = parser::parse(ir).unwrap();
    assert_eq!(interpreter::run(&m, "probe", &[0, 37], 100), Ok(37));
    for (from, to) in [
        ("ptr %p, i32", "ptr %missing, i32"),
        ("i32 0", "i32 2"),
        ("i32 3", "i32 4"),
        ("i32 1", "i32 -1"),
        ("i32 0", "i32 %n"),
        ("metadata !42", "metadata !scope"),
        ("metadata !42", "i32 42"),
        ("call void", "call fastcc void"),
        ("call void", "call i32"),
        ("prefetch.p0", "prefetch.p1"),
    ] {
        assert!(parser::parse(&ir.replace(from, to)).is_err(), "{to}");
    }
}
