#![forbid(unsafe_code)]
//! Straight-line modules retain the staged-buffer interface even without loads.
use remelt::{codegen, interpreter, parser};
use std::{env, fmt::Write, fs, path::PathBuf, process::Command};

struct Workspace(PathBuf);
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Workspace {
    fn new(label: &str) -> Self {
        let dir = env::temp_dir().join(format!(
            "remelt-scalar-buffer-{label}-{}",
            std::process::id()
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn run(&self, tool: &str, args: &[&str]) {
        let run = Command::new(tool)
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{tool}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
}

#[test]
fn scalar_adapter_matches_interpreter_and_preserves_bytes() {
    let m = parser::parse(
        r#"
define i8 @ignore(ptr %p, i8 %x) {
  %r = add i8 %x, 1
  ret i8 %r
}
define i64 @token(ptr %p) {
  %v = ptrtoint ptr %p to i64
  ret i64 %v
}
define i32 @divide(ptr %p, i32 %x) {
  %q = udiv i32 42, %x
  ret i32 %q
}
define i8 @none() {
  ret i8 0
}
"#,
    )
    .unwrap();
    let mut code = codegen::generate(&m).unwrap();
    assert!(code.contains("pub fn entry_0("));
    assert!(!code.contains("struct Machine") && !code.contains("Vec::with_capacity"));
    code.push_str("\nfn main() {\n");
    for (name, args) in [
        ("ignore", &[0x1ffu64][..]),
        ("ignore", &[]),
        ("token", &[]),
        ("divide", &[0]),
        ("divide", &[2]),
        ("none", &[]),
        ("missing", &[]),
    ] {
        for n in [0, 3] {
            for fuel in 0..=9 {
                let mut bytes = vec![91; n];
                let result = interpreter::run_with_buffer(&m, name, &mut bytes, args, fuel);
                let expected = result.as_ref().copied().map_err(String::as_str);
                writeln!(code,"{{let mut b=[91;{n}]; assert_eq!(run_with_buffer({name:?},&mut b,&{args:?},{fuel}).as_ref().map(|v| *v).map_err(|e|e.as_str()),{expected:?}); assert_eq!(b,[91;{n}]);}}").unwrap();
            }
        }
    }
    code.push_str(
        r#"
    let mut bytes = vec![19; MEMORY_LIMIT + 1];
    assert_eq!(run_with_buffer("token",&mut bytes,&[],0), Err("out of fuel".into()));
    assert_eq!(run_with_buffer("token",&mut bytes,&[],u64::MAX), Err("memory limit".into()));
    assert_eq!(run_with_buffer("token",&mut [],&vec![0;65536],0), Err("argument count".into()));
    assert_eq!(run_with_buffer("token",&mut [],&[],2), Ok(1u64 << 32));
    assert_eq!(run_with_buffer("ignore",&mut [1,2,3],&[42],8), Ok(43));
}
"#,
    );
    let work = Workspace::new("guest");
    fs::write(work.0.join("guest.rs"), code).unwrap();
    let mut args = vec!["--edition=2024", "-Dwarnings", "guest.rs", "-o", "guest"];
    if cfg!(target_os = "linux") {
        args.extend(["-C", "link-arg=-fuse-ld=mold"]);
    }
    work.run("rustc", &args);
    work.run("./guest", &[]);
}

#[cfg(target_os = "linux")]
#[test]
fn eliminated_load_is_still_callable_from_c() {
    let work = Workspace::new("native");
    fs::write(
        work.0.join("source.c"),
        r#"
unsigned erased(const unsigned char *p, unsigned x) {
    unsigned redundant = *p;
    return x + (redundant - redundant);
}
"#,
    )
    .unwrap();
    let cc = env::var("CLANG").unwrap_or_else(|_| "clang".into());
    work.run(
        &cc,
        &["-O2", "-S", "-emit-llvm", "source.c", "-o", "source.ll"],
    );
    let ir = fs::read_to_string(work.0.join("source.ll")).unwrap();
    assert!(!ir.contains(" = load "));
    work.run(
        env!("CARGO_BIN_EXE_remelt"),
        &[
            "emit",
            "source.ll",
            "--opt",
            "--emit",
            "c-abi",
            "-o",
            "package",
        ],
    );
    let source = fs::read_to_string(work.0.join("package/lib.rs")).unwrap();
    assert!(source.contains("pub fn entry_0(") && !source.contains("struct Machine"));
    work.run("python3", &["package/build.py"]);
    fs::write(
        work.0.join("check.c"),
        r#"
#include "remelt.h"
#include <assert.h>
int main(void) {
    uint64_t id = remelt_buffer_new(3);
    assert(id && remelt_buffer_write(id,0,71) == REMELT_OK);
    assert(remelt_buffer_call_erased(6,id,42).status == REMELT_OUT_OF_FUEL);
    struct remelt_result_erased out = remelt_buffer_call_erased(7,id,42);
    assert(out.status == REMELT_OK && out.value == 42);
    assert(remelt_buffer_read(id,0) == 71);
    assert(remelt_buffer_free(id) == REMELT_OK);
    assert(remelt_buffer_call_erased(7,id,42).status == REMELT_TRAP);
}
"#,
    )
    .unwrap();
    work.run(
        &cc,
        &[
            "-std=c11",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-fuse-ld=mold",
            "-Ipackage",
            "check.c",
            "package/libremelt.a",
            "-pthread",
            "-ldl",
            "-lm",
            "-o",
            "check",
        ],
    );
    work.run("./check", &[]);
}
