#![forbid(unsafe_code)]
//! Compare extended C control flow, address spaces and variadic calls to native execution of the very same Clang modules.
use remelt::{codegen, interpreter, opt, parser};
use std::{env, fmt::Write, fs, path::PathBuf, process::Command};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Workspace {
    fn run(&self, command: &mut Command) -> Vec<u8> {
        let result = command.current_dir(&self.0).output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    }
}

#[test]
fn computed_goto_matches_native_clang() {
    compare(
        "labels",
        r#"
unsigned probe(unsigned x) {
    static void *table[] = {&&a, &&b, &&c};
    if (x > 2) return 0;
    goto *table[x];
a:  return 11;
b:  return 22;
c:  return 33;
}
"#,
        |i| if i < 3 { 11 * (i + 1) } else { 0 },
    );
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn variadic_matches_native_clang() {
    compare(
        "variadic",
        r#"
#include <stdarg.h>
__attribute__((noinline)) unsigned sum(unsigned first, ...) {
    va_list ap, copy;
    va_start(ap, first);
    va_copy(copy, ap);
    unsigned r = first + *va_arg(ap, unsigned*);
    for (unsigned i = 0; i < 9; ++i) r += va_arg(ap, unsigned);
    r += va_arg(ap, unsigned long);
    r += *va_arg(copy, unsigned*);
    va_end(copy);
    va_end(ap);
    return r;
}
unsigned probe(unsigned x) {
    return sum(1u, &x, x, 2u, 3u, 4u, 5u, 6u, 7u, 8u, 9u, 500ul);
}
"#,
        |i| 545 + 3 * i,
    );
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn flat_address_space_matches_clang() {
    compare(
        "spaces",
        r#"
typedef unsigned __attribute__((address_space(1))) alias_word;
__attribute__((noinline)) unsigned read_alias(alias_word *source) {
    alias_word *p = source + 1;
    *p += 7;
    unsigned *flat = (unsigned *)p;
    return *flat ^ source[0];
}
unsigned probe(unsigned x) {
    unsigned words[2];
    words[0] = x;
    words[1] = x*3;
    return read_alias((alias_word *)words);
}
"#,
        |x| (x * 3 + 7) ^ x,
    );
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn tied_registers_match_clang() {
    compare(
        "registers",
        r#"
unsigned probe(unsigned x) {
    unsigned long y = (unsigned long)x * 17;
    unsigned long *p = &y;
    __asm__("" : "+r"(p));
    unsigned long v = *p;
    __asm__("" : "+r"(v));
    return (unsigned)v + 11;
}
"#,
        |x| x * 17 + 11,
    );
}

#[test]
fn integer_intrinsics_match_clang() {
    compare(
        "intrinsics",
        r#"
unsigned probe(unsigned x) {
    unsigned a = 0xfedc1234u + x;
    unsigned b = __builtin_rotateleft32(a, x);
    unsigned c = __builtin_rotateright32(a ^ (x * 65535u), x);
    int d = __builtin_elementwise_add_sat(2147483600, (int)x);
    int e = __builtin_elementwise_sub_sat(-2147483600, (int)x);
    return b ^ c ^ (unsigned)d ^ ((unsigned)e * 19u);
}
"#,
        |x| {
            let a = 0xfedc1234u32 + x;
            let b = a.rotate_left(x);
            let c = (a ^ (x * 65535)).rotate_right(x);
            let d = 2147483600i32.saturating_add(x as i32) as u32;
            let e = (-2147483600i32).saturating_sub(x as i32) as u32;
            b ^ c ^ d ^ e.wrapping_mul(19)
        },
    );
}

fn compare(kind: &str, case: &str, reference: fn(u32) -> u32) {
    let dir = env::temp_dir().join(format!("remelt-{kind}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let work = Workspace(dir);
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    fs::write(work.0.join("branch.c"), case).unwrap();
    fs::write(
        work.0.join("driver.c"),
        r#"
#include <stdio.h>
unsigned probe(unsigned);
int main(void) {
    for (unsigned i=0; i<256; ++i) printf("%u\n", probe(i));
}
"#,
    )
    .unwrap();

    let mut driver = String::from("#![forbid(unsafe_code)]\n");
    let mut checks = String::new();
    let mut expected = Vec::new();
    for level in ["0", "1", "2", "3", "s", "z"] {
        let mut compile = Command::new(&clang);
        if kind == "cleanup" {
            compile.arg("-fexceptions");
        }
        work.run(compile.arg(format!("-O{level}")).args([
            "-S",
            "-emit-llvm",
            "branch.c",
            "-o",
            "branch.ll",
        ]));
        let ir = fs::read_to_string(work.0.join("branch.ll")).unwrap();
        let mut module = parser::parse(&ir).unwrap_or_else(|e| panic!("-O{level}: {e}"));
        if kind == "variadic" {
            assert!(
                ir.contains("llvm.va_start")
                    && ir.contains("llvm.va_copy")
                    && ir.contains("llvm.va_end")
            );
            assert_eq!(
                interpreter::run(&module, "sum", &[1, 0], 2000),
                Err("unknown function".into())
            );
        } else if kind == "cleanup" {
            if level == "0" {
                assert!(ir.contains("invoke ") && ir.contains("landingpad "));
                assert!(
                    parser::parse(&ir.replace("invoke i32 @more(", "invoke i32 @missing("))
                        .is_err()
                );
                assert!(parser::parse(&ir.replace("cleanup", "filter")).is_err());
            }
        } else if kind == "intrinsics" {
            if level == "0" {
                for intrinsic in [
                    "llvm.fshl.",
                    "llvm.fshr.",
                    "llvm.sadd.sat.",
                    "llvm.ssub.sat.",
                ] {
                    assert!(ir.contains(intrinsic), "{intrinsic}");
                }
            }
        } else if kind == "registers" {
            assert!(ir.contains("ptr asm ") && ir.contains("i64 asm "));
            for (from, to) in [
                ("asm \"\"", "asm \"nop\""),
                ("asm \"\"", "asm sideeffect \"\""),
                ("=r,0,", "=r,r,"),
                ("~{flags}", "~{memory}"),
                ("i64 asm ", "i32 asm "),
                ("ptr asm ", "i64 asm "),
                ("x86_64-", "aarch64-"),
            ] {
                assert!(parser::parse(&ir.replace(from, to)).is_err(), "{to}");
            }
        } else if kind == "spaces" {
            assert!(ir.contains("addrspacecast ptr ") && ir.contains("ptr addrspace(1)"));
        } else if level == "0" {
            assert!(ir.contains("indirectbr ptr ") && ir.contains("blockaddress("));
        }
        let mut cc = Command::new(&clang);
        if cfg!(target_os = "linux") {
            cc.arg("-fuse-ld=mold");
        }
        work.run(cc.args(["branch.ll", "driver.c", "-o", "native"]));
        let native = work.run(&mut Command::new(work.0.join("native")));
        let values = String::from_utf8(native.clone()).unwrap();
        assert_eq!(values.lines().count(), 256);
        for (i, line) in (0u32..).zip(values.lines()) {
            let reference = reference(i);
            assert_eq!(line.parse::<u32>().unwrap(), reference);
        }
        for mode in ["default", "optimized"] {
            if mode == "optimized" {
                opt::promote(&mut module);
                opt::fold(&mut module);
            }
            let mut interpreted = String::new();
            for i in 0..256u32 {
                let x = u64::from(i);
                let value = interpreter::run(&module, "probe", &[x], 2000).unwrap();
                writeln!(interpreted, "{value}").unwrap();
            }
            assert_eq!(
                interpreted.as_bytes(),
                native,
                "interpreter -O{level} {mode}"
            );
            let name = format!("jump_{level}_{mode}");
            let source = codegen::generate(&module).unwrap();
            fs::write(work.0.join(format!("{name}.rs")), source).unwrap();
            writeln!(driver, "mod {name};").unwrap();
            writeln!(checks, "check({name}::run);").unwrap();
            if kind == "variadic" {
                writeln!(
                    checks,
                    r#"assert_eq!({name}::run("sum",&[1,0],2000),Err("unknown function".into()));"#
                )
                .unwrap();
            }
            expected.extend_from_slice(&native);
        }
    }
    driver.push_str(
        r#"
fn check(run: fn(&str,&[u64],u64)->Result<u64,String>){
    for i in 0..256u32 {
        let x=u64::from(i);
        println!("{}",run("probe",&[x],2000).unwrap());
    }
}
fn main() {
"#,
    );
    driver.push_str(&checks);
    driver.push_str("}\n");
    fs::write(work.0.join("driver.rs"), driver).unwrap();
    let mut rustc = Command::new("rustc");
    if cfg!(target_os = "linux") {
        rustc.args(["-C", "link-arg=-fuse-ld=mold"]);
    }
    work.run(rustc.args([
        "--edition=2024",
        "-Dwarnings",
        "driver.rs",
        "-o",
        "generated",
    ]));
    let actual = work.run(&mut Command::new(work.0.join("generated")));
    assert_eq!(actual, expected, "generated {kind}");
}

#[test]
fn lowered_predecessors_and_invalid_tokens() {
    let ir = r#"
define i8 @choose(i1 %c) {
entry:
  %addr = select i1 %c, ptr blockaddress(@choose, %a), ptr blockaddress(@choose, %b)
  indirectbr ptr %addr, [label %a,
                         label %b]
a:
  %x = phi i8 [ 12, %entry ]
  ret i8 %x
b:
  %y = phi i8 [ 34, %entry ]
  ret i8 %y
}
define void @other() {
entry:
  indirectbr ptr blockaddress(@choose, %a), [label %a]
a:
  ret void
}
define void @missing() {
entry:
  br i1 true, label %jump, label %b
jump:
  indirectbr ptr blockaddress(@missing, %b), [label %a]
a:
  ret void
b:
  ret void
}
define void @empty() {
  indirectbr ptr null, []
}
"#;
    let mut module = parser::parse(ir).unwrap();
    for _ in 0..2 {
        assert_eq!(interpreter::run(&module, "choose", &[1], 64), Ok(12));
        assert_eq!(interpreter::run(&module, "choose", &[0], 64), Ok(34));
        for name in ["other", "missing", "empty"] {
            assert_eq!(
                interpreter::run(&module, name, &[], 64),
                Err("reached unreachable".into())
            );
        }
        opt::fold(&mut module);
    }
}

#[test]
fn validates_label_identity_and_destination_set() {
    let ir = "define void @f() {\nentry:\nindirectbr ptr blockaddress(@f, %b), [label %b]\nb:\nret void\n}";
    assert!(parser::parse(ir).is_ok());
    for bad in [
        ir.replace("@f, %b", "@unknown, %b"),
        ir.replace("@f, %b", "@f, %entry"),
        ir.replace("@f, %b", "@f, %bad"),
        ir.replace("label %b", "label %b, label %b"),
        ir.replace("label %b", "label %unknown"),
        ir.replace("label %b", "label %entry"),
        ir.replace("ptr blockaddress", "i64 blockaddress"),
        ir.replace("[label %b]", "[label %b,]"),
        ir.replace("[label %b]", "[label %b]\nret void"),
    ] {
        assert!(parser::parse(&bad).is_err(), "{bad}");
    }
}

#[test]
fn local_function_tables_are_distinct_from_label_tables() {
    let ir = r#"
@table = private constant [3 x ptr] [ptr @foo, ptr null, ptr blockaddress(@jump, %next)]
define i8 @foo() {
  ret i8 44
}
define i8 @jump(i64 %n) {
  %p = getelementptr [3 x ptr], ptr @table, i64 0, i64 %n
  %v = load ptr, ptr %p
  indirectbr ptr %v, [label %next]
next:
  ret i8 55
}
define i8 @call(i64 %n) {
  %p = getelementptr [3 x ptr], ptr @table, i64 0, i64 %n
  %v = load ptr, ptr %p
  %r = call i8 %v()
  ret i8 %r
}
"#;
    let m = parser::parse(ir).unwrap();
    for i in 0..=2 {
        let call = interpreter::run(&m, "call", &[i], 100);
        let jump = interpreter::run(&m, "jump", &[i], 100);
        assert_eq!(call.ok(), (i == 0).then_some(44));
        assert_eq!(jump.ok(), (i == 2).then_some(55));
    }
}

#[test]
fn check_address_space_boundaries() {
    let ir = r#"
target datalayout = "e-p:64:64-p1:64:64-i64:64"
target triple = "x86_64-pc-linux-gnu"
define i8 @probe(i8 %v) {
  %a = alloca [2 x i8]
  %p = addrspacecast ptr %a to ptr addrspace(1)
  %q = getelementptr i8, ptr addrspace(1) %p, i64 1
  store i8 %v, ptr addrspace(1) %q
  %b = addrspacecast ptr addrspace(1) %q to ptr
  %r = load i8, ptr %b
  ret i8 %r
}
"#;
    let module = parser::parse(ir).unwrap();
    assert_eq!(interpreter::run(&module, "probe", &[231], 100), Ok(231));
    for bad in [
        ir.replace("x86_64", "aarch64"),
        ir.replace("gnu", "gnux32"),
        ir.replace("linux", "windows"),
        ir.replace("p1:64:64", "p1:32:32"),
        ir.replace("p1:64:64", "p1:64:64:64:32"),
        ir.replace("p1:64:64", "p1:64:64-ni:1"),
        ir.replace("p1:64:64", "p1:64:64-p1:64:64"),
        ir.replace("p1:64:64", "p1:64:64-A1"),
        ir.replace("p:64:64", "p:64:64:64:32"),
        ir.replace("addrspace(1)", "addrspace(256)"),
        ir.replace("addrspace(1)", "addrspace(0)"),
        ir.replace("addrspacecast", "bitcast"),
        ir.replace("addrspacecast ptr %a", "addrspacecast i64 1"),
        ir.replace("ptr addrspace(1) %p", "ptr %p"),
        ir.replace("load i8, ptr %b", "load i8, ptr %q"),
        ir.replace("target datalayout", ";target datalayout"),
        ir.replace("target triple", ";target triple"),
    ] {
        assert!(parser::parse(&bad).is_err(), "{bad}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn c_cleanup_runs_on_normal_edges() {
    compare(
        "cleanup",
        r#"
static unsigned state;
static void set_state(unsigned *p){ state = *p + 1; }
unsigned more(unsigned);
unsigned probe(unsigned x){
  state = 0;
  unsigned result;
  {
    unsigned saved __attribute__((cleanup(set_state))) = x;
    result = more(x);
  }
  return state + result;
}
unsigned more(unsigned a){return a+3;}
"#,
        |i| 2 * i + 4,
    );
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn pointer_lanes_keep_the_selected_allocation() {
    let source = include_str!("new_ir/pointer_lanes.ll");
    for bad in [
        source.replace("phi <2 x ptr>", "phi <2 x i64>"),
        source.replace("extractelement <2 x ptr>", "extractelement <2 x i64>"),
        source.replace("<2 x ptr> %pair, <2 x i32>", "<2 x i64> %pair, <2 x i32>"),
        source.replace(
            "<2 x ptr> %chosen, <2 x ptr>",
            "<2 x ptr> %chosen, <2 x i64>",
        ),
    ] {
        assert!(parser::parse(&bad).is_err());
    }
    let dir = env::temp_dir().join(format!("remelt-lanes-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let w = Workspace(dir);
    fs::write(w.0.join("input.ll"), source).unwrap();
    fs::write(
        w.0.join("client.c"),
        r#"
#include <stdio.h>
unsigned probe(unsigned);
int main(void) { for(unsigned x=0;x<256;++x) printf("%u\n", probe(x)); }
"#,
    )
    .unwrap();
    w.run(
        Command::new(env::var_os("CLANG").unwrap_or_else(|| "clang".into())).args([
            "-O2",
            "input.ll",
            "client.c",
            "-fuse-ld=mold",
            "-o",
            "native",
        ]),
    );
    let bytes = w.run(&mut Command::new(w.0.join("native")));
    let mut m = parser::parse(source).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut m);
            opt::narrow_unsigned(&mut m);
            opt::fold(&mut m);
        }
        let mut results = String::new();
        for x in 0..256 {
            let result = interpreter::run(&m, "probe", &[x], 500).unwrap();
            writeln!(results, "{result}").unwrap();
        }
        assert_eq!(results.as_bytes(), bytes);
        let mut rust = codegen::generate(&m).unwrap();
        rust.push_str(
            r#"fn main(){for x in 0..256 {println!("{}",run("probe",&[x],500).unwrap());}}"#,
        );
        fs::write(w.0.join("client.rs"), rust).unwrap();
        w.run(Command::new("rustc").args([
            "--edition=2024",
            "client.rs",
            "-C",
            "link-arg=-fuse-ld=mold",
            "-o",
            "guest",
        ]));
        assert_eq!(w.run(&mut Command::new(w.0.join("guest"))), bytes);
    }
}
