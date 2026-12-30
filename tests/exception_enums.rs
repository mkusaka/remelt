#![forbid(unsafe_code)]
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use remelt::{codegen, interpreter, opt, parser};
use std::{env, fmt::Write, fs, path::PathBuf, process::Command};

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn reject_bad_enums(ir: &str) {
    for (from, to) in [
        (r#"c"5Error\00""#, r#"c"5Other\00""#),
        ("i64 2), ptr @_ZTS5Error", "i64 3), ptr @_ZTS5Error"),
        ("ptr @_ZTS5Error", "ptr @_ZTS6Status"),
        ("$_ZTI5Error = comdat any", ""),
        ("store i64 -9,", "store i32 -9,"),
        ("store i64 -9,", "br label %split\nsplit:\n  store i64 -9,"),
        ("@_ZTI5Error, ptr null", "@_ZTI6Reason, ptr null"),
        ("@_ZTI5Error, ptr null", "@_ZTI5Error, ptr @test"),
    ] {
        let bad = ir.replacen(from, to, 1);
        assert_ne!(ir, bad);
        assert!(parser::parse(&bad).is_err(), "{from} -> {to}");
    }
    // Update symbols, type names and COMDATs together. A malformed
    // component must still fail even if all cross-references agree.
    for code in [
        "N3app6cache5ErrorE",
        "N0app5cache5ErrorE",
        "N3app5cache5ErrorX",
        "N3app5store5ErrorE",
    ] {
        let bad = ir.replace("N3app5cache5ErrorE", code);
        assert_ne!(bad, ir);
        assert!(parser::parse(&bad).is_err(), "{code}");
    }
    let mut crowded = String::new();
    for name in ["b", "c", "a", "h", "s", "t", "i", "j", "l", "m", "f", "d"] {
        writeln!(crowded, "@_ZTI{name} = external constant ptr").unwrap();
    }
    crowded.push_str(ir);
    assert!(
        parser::parse(&crowded)
            .unwrap_err()
            .contains("too many exception descriptors")
    );
}

#[test]
fn nominal_enums_and_long_long_match_native_cpp() {
    let path = env::temp_dir().join(format!("remelt-enums-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let dir = Temp(path);
    let run = |name: &str, args: &[&str]| {
        let out = Command::new(name)
            .args(args)
            .current_dir(&dir.0)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    // Identical 64-bit values must reach distinct nominal handlers.
    fs::write(
        dir.0.join("error.cc"),
        r#"
enum class Error : long long { Missing = 0x100000003LL, Denied = -9 };
enum class Status : long long { Halt = 0x100000003LL };
enum Reason { Empty, Busy };
namespace app::cache { enum class Error : long long { Fault = 0x100000003LL }; }
namespace app::store { enum class Error : long long { Fault = 0x100000003LL }; }
extern "C" __attribute__((noinline)) int raise_error(int x) {
    if (x < -20) throw Error::Denied;
    if (x < -10) throw Error::Missing;
    if (x < 0) throw Status::Halt;
    if (x < 10) throw Busy;
    if (x < 20) throw 0x100000003LL;
    if (x < 30) throw 0x100000003ULL;
    if (x < 35) throw app::cache::Error::Fault;
    if (x < 40) throw app::store::Error::Fault;
    return x + 3;
}
extern "C" __attribute__((noinline)) int reroute(int x, const void** seen) {
    try { return raise_error(x); }
    catch (app::cache::Error& e) {
        *seen = &e;
        e = static_cast<app::cache::Error>(0x200000003LL);
        throw;
    }
    catch (long long& n) {
        *seen = &n;
        n += 0x200000000LL;
        throw;
    }
}
extern "C" int test(int x) {
    const void* seen = nullptr;
    try {
        if (x > 50) throw Error::Missing;
        return reroute(x, &seen);
    }
    catch (app::store::Error) { return seen ? 0 : 101; }
    catch (app::cache::Error& e) {
        return seen == &e ? (int)((long long)e >> 32) + 100 : 0;
    }
    catch (Status s) { return s == Status::Halt ? 81 : 82; }
    catch (long long& n) { return seen == &n ? (int)(n >> 32) + 20 : 0; }
    catch (Reason r) { return (int)r + 40; }
    catch (Error e) { return e == Error::Missing ? 61 : 62; }
    catch (unsigned long long n) { return seen ? 0 : (int)(n >> 32) + 90; }
}
"#,
    )
    .unwrap();
    fs::write(
        dir.0.join("driver.cc"),
        r#"
#include <stdio.h>
extern "C" int test(int);
int main() {
    for(int x=-64;x<64;++x) printf("%d\n",test(x));
}
"#,
    )
    .unwrap();
    for level in ["-O0", "-O2"] {
        run(
            "clang++",
            &[level, "-S", "-emit-llvm", "error.cc", "-o", "error.ll"],
        );
        run(
            "clang++",
            &["error.ll", "driver.cc", "-fuse-ld=mold", "-o", "native"],
        );
        let native = run("./native", &[]);
        let ir = fs::read_to_string(dir.0.join("error.ll")).unwrap();
        for name in [
            "5Error",
            "6Status",
            "6Reason",
            "x",
            "y",
            "N3app5store5ErrorE",
            "N3app5cache5ErrorE",
        ] {
            assert!(ir.contains(&format!("catch ptr @_ZTI{name}")));
        }
        assert_eq!(ir.matches("invoke void @__cxa_rethrow()").count(), 2);
        let mut module = parser::parse(&ir).unwrap();
        reject_bad_enums(&ir);
        for optimized in [false, true] {
            if optimized {
                opt::promote(&mut module);
                opt::narrow_unsigned(&mut module);
                opt::fold(&mut module);
            }
            // A rethrow preserves the address and mutation. A miss leaves seen null.
            for (x, result) in [(10, 23), (20, 91), (30, 102), (35, 101)] {
                assert_eq!(
                    interpreter::run(&module, "test", &[x], 500).unwrap(),
                    result
                );
            }
            let mut expected = String::new();
            for x in -64i32..64 {
                let result = interpreter::run(&module, "test", &[x as u64], 500).unwrap();
                writeln!(expected, "{result}").unwrap();
            }
            assert_eq!(native, expected.as_bytes(), "{level} interpreter");
            let mut code = codegen::generate(&module).unwrap();
            code.push_str(
                r#"
fn main() {
    let mut m=Instance::new();
    for x in -64i32..64 {
        println!("{}",m.run("test",&[x as u64],500).unwrap());
        let Instance(Session(Some(machine)))=&m else { panic!("closed") };
        assert_eq!(machine.live, 0, "live guest bytes after test({x})");
        assert!(machine.heap.is_empty() && machine.stack.is_empty());
        assert!(machine.storage.is_empty() && machine.exception.is_none());
    }
}
"#,
            );
            fs::write(dir.0.join("test.rs"), code).unwrap();
            run(
                "rustc",
                &[
                    "--edition=2024",
                    "-Dwarnings",
                    "-C",
                    "link-arg=-fuse-ld=mold",
                    "test.rs",
                    "-o",
                    "translated",
                ],
            );
            assert_eq!(run("./translated", &[]), native, "{level} generated");
        }
    }
}

#[test]
fn eh_enum_names_and_metadata_are_bounded() {
    fn module(code: &str) -> String {
        let n = code.len() + 1;
        format!(
            r#"@_ZTVN10__cxxabiv116__enum_type_infoE = external global [0 x ptr]
$_ZTS{code} = comdat any
$_ZTI{code} = comdat any
@_ZTS{code} = linkonce_odr dso_local constant [{n} x i8] c"{code}\00", comdat, align 1
@_ZTI{code} = linkonce_odr dso_local constant {{ ptr, ptr }} {{ ptr getelementptr inbounds (ptr, ptr @_ZTVN10__cxxabiv116__enum_type_infoE, i64 2), ptr @_ZTS{code} }}, comdat, align 8
declare void @__cxa_throw(ptr, ptr, ptr)
define void @throw_enum() {{
entry:
  %obj = call ptr @__cxa_allocate_exception(i64 4)
  store i32 1, ptr %obj
  call void @__cxa_throw(ptr %obj, ptr @_ZTI{code}, ptr null)
  unreachable
}}"#
        )
    }
    for code in [
        "N3app6_ErrorE".to_string(),
        "N1a1b1c1d1e1f1g1hE".to_string(),
        format!("N128{}104{}E", "a".repeat(128), "b".repeat(104)),
    ] {
        let m = parser::parse(&module(&code)).unwrap();
        assert_eq!(
            interpreter::run(&m, "throw_enum", &[], 100),
            Err("uncaught exception".into())
        );
    }
    for code in [
        "7Error".to_string(),
        "N1a1b1c1d1e1f1g1h1iE".to_string(),
        "N12_GLOBAL__N_15ErrorE".to_string(),
        "N3app5Er.orE".to_string(),
        format!("129{}", "a".repeat(129)),
        format!("N128{}105{}E", "a".repeat(128), "b".repeat(105)),
    ] {
        assert_eq!(
            parser::parse(&module(&code)).unwrap_err(),
            "unsupported enum exception descriptor",
            "{code}"
        );
    }
    let ir = module("5Error");
    let descriptor = ir.lines().find(|s| s.starts_with("@_ZTI5Error =")).unwrap();
    let mut crowded = ir.clone();
    for i in 0..53 {
        writeln!(crowded, "\n$_ZTS{i} = comdat any").unwrap();
    }
    for bad in [
        format!("{ir}\n{descriptor}"),
        ir.replace(descriptor, ""),
        crowded,
        ir.replace(
            "store i32 1",
            "%obj = call ptr @__cxa_allocate_exception(i64 4)\n  store i32 1",
        ),
    ] {
        assert!(parser::parse(&bad).is_err());
    }
}
