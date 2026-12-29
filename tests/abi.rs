#![forbid(unsafe_code)]
#![cfg(target_os = "linux")]

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const BIN: &str = env!("CARGO_BIN_EXE_remelt");

struct Fixture(PathBuf);
impl Fixture {
    fn new(label: &str) -> Self {
        let path = env::temp_dir().join(format!("remelt-c-abi-{label}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ok(dir: &Path, tool: &str, args: &[&str]) {
    let run = Command::new(tool)
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{tool}: {}",
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn clang_ir_is_callable_from_c_without_rust_symbol_attributes() {
    let dir = Fixture::new("native");
    let root = &dir.0;
    fs::write(
        root.join("math.c"),
        r#"
#include <stdint.h>
uint32_t plus(uint32_t x, uint32_t y) { return x + y; }
uint64_t quotient(uint64_t x, uint64_t y) { return x / y; }
uint8_t twice(uint8_t x) { return x + x; }
float mul(float x, float y) { return x * y; }
double negate(double x) { return -x; }
void nothing(void) {}
uint8_t update(uint8_t *buf, uint64_t index) {
    buf[0] += 1;
    buf[index] ^= 0x80;
    return buf[0];
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("consumer.c"),
        r#"
#include "remelt.h"
#include <assert.h>
#include <math.h>
#include <pthread.h>
#ifdef NATIVE
#include "remelt_aliases.h"
#include <signal.h>
#include <sys/wait.h>
#include <unistd.h>
#endif
uint32_t plus(uint32_t, uint32_t);
uint64_t quotient(uint64_t, uint64_t);
uint8_t twice(uint8_t);
float mul(float, float);
double negate(double);
static uint64_t buffer;
static void *other_thread(void *unused) {
    (void)unused;
    uint64_t local = remelt_buffer_new(2);
    assert(local != 0 && local != buffer);
    assert(remelt_buffer_read(buffer, 0) == -1);
    assert(remelt_buffer_write(buffer, 0, 42) == REMELT_TRAP);
    assert(remelt_buffer_call_update(1000, buffer, 1).status == REMELT_TRAP);
    assert(remelt_buffer_free(buffer) == REMELT_TRAP);
    assert(remelt_buffer_free(local) == REMELT_OK);
    return 0;
}
int main(void) {
    assert(remelt_buffer_new(UINT64_MAX) == 0);
    buffer = remelt_buffer_new(2);
    assert(buffer != 0 && remelt_buffer_new(1) == 0);
    assert(remelt_buffer_read(buffer, 1) == 0);
    assert(remelt_buffer_read(buffer, UINT64_MAX) == -1);
    assert(remelt_buffer_write(buffer, 2, 0) == REMELT_TRAP);
    assert(remelt_buffer_write(buffer, 0, 41) == REMELT_OK);
    pthread_t worker;
    assert(pthread_create(&worker, NULL, other_thread, NULL) == 0);
    assert(pthread_join(worker, NULL) == 0);
    struct remelt_result_update change = remelt_buffer_call_update(1000, buffer, 1);
    assert(change.status == REMELT_OK && change.value == 42);
    assert(remelt_buffer_read(buffer, 0) == 42 && remelt_buffer_read(buffer, 1) == 128);
    assert(remelt_buffer_call_update(1000, buffer, 2).status == REMELT_TRAP);
    assert(remelt_buffer_call_update(1, buffer, 1).status == REMELT_OUT_OF_FUEL);
    assert(remelt_buffer_read(buffer, 0) == 42 && remelt_buffer_read(buffer, 1) == 128);
    assert(remelt_buffer_free(buffer) == REMELT_OK);
    assert(remelt_buffer_free(buffer) == REMELT_TRAP);
    uint64_t next = remelt_buffer_new(0);
    assert(next && next != buffer && remelt_buffer_read(next, 0) == -1);
    assert(remelt_buffer_call_update(1000, buffer, 1).status == REMELT_TRAP);
    assert(remelt_buffer_free(next) == REMELT_OK);
    for (unsigned x = 0; x <= 255; x++) {
        struct remelt_result_twice a = remelt_call_twice(100, x);
        assert(a.status == REMELT_OK && a.value == twice(x));
        struct remelt_result_plus b = remelt_call_plus(100, x, UINT32_MAX);
        assert(b.status == REMELT_OK && b.value == plus(x, UINT32_MAX));
        struct remelt_result_quotient c = remelt_call_quotient(100, UINT64_MAX, x + 1);
        assert(c.status == REMELT_OK && c.value == quotient(UINT64_MAX, x + 1));
    }
    struct remelt_result_quotient d = remelt_call_quotient(100, 42, 0);
    assert(d.status == REMELT_TRAP && d.value == 0);
    assert(remelt_call_plus(0, 1, 2).status == REMELT_OUT_OF_FUEL);
    assert(remelt_call_nothing(100).status == REMELT_OK);
    assert(remelt_call_mul(100, 1.5f, -2.0f).value == mul(1.5f, -2.0f));
    assert(remelt_call_negate(100, 1.5).value == negate(1.5));
    assert(signbit(remelt_call_negate(100, 0.0).value));
#ifdef NATIVE
    uint32_t (*add)(uint32_t, uint32_t) = REMELT_SYMBOL_plus;
    assert(add(UINT32_MAX, 2) == plus(UINT32_MAX, 2));
    assert(remelt_native_quotient(UINT64_MAX, 7) == quotient(UINT64_MAX, 7));
    assert(remelt_native_mul(1.5f, -2.0f) == mul(1.5f, -2.0f));
    assert(signbit(remelt_native_negate(0.0)));
    remelt_native_nothing();
    pid_t pid = fork();
    assert(pid >= 0);
    if (!pid) { (void) remelt_native_quotient(7, 0); _exit(1); }
    int status;
    assert(waitpid(pid, &status, 0) == pid);
    assert(WIFSIGNALED(status) && WTERMSIG(status) == SIGABRT);
#endif
}
"#,
    )
    .unwrap();
    for level in ["-O0", "-O2"] {
        ok(
            root,
            "clang",
            &[
                level,
                "-ffreestanding",
                "-S",
                "-emit-llvm",
                "math.c",
                "-o",
                "math.ll",
            ],
        );
        let mut args = vec!["emit", "math.ll", "--emit", "c-abi", "-o", "package"];
        if level == "-O2" {
            args.push("--opt");
        }
        ok(root, BIN, &args);
        let text = fs::read_to_string(root.join("package/lib.rs")).unwrap();
        assert!(text.contains("#![forbid(unsafe_code)]"));
        assert!(!text.contains("#[unsafe"));
        let define = if level == "-O2" {
            ok(root, "python3", &["package/build.py", "--native"]);
            "-DNATIVE"
        } else {
            ok(root, "python3", &["package/build.py"]);
            "-UNATIVE"
        };
        ok(
            root,
            "clang",
            &[
                "-std=c11",
                define,
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fuse-ld=mold",
                "-Ipackage",
                "consumer.c",
                "math.c",
                "package/libremelt.a",
                "-pthread",
                "-ldl",
                "-lm",
                "-o",
                "consumer",
            ],
        );
        ok(root, "./consumer", &[]);
        assert!(
            !Command::new(BIN)
                .current_dir(root)
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        );
        fs::remove_dir_all(root.join("package")).unwrap();
    }
}

#[test]
fn only_eligible_public_definitions_cross_the_boundary() {
    let dir = Fixture::new("exports");
    let root = &dir.0;
    let input = root.join("input.ll");
    let hidden = "define internal i32 @helper() {\n ret i32 0\n}\ndefine ptr @pointer(ptr %p) {\n ret ptr %p\n}\ndefine i32 @has.dot() {\n ret i32 1\n}\n";
    fs::write(&input, hidden).unwrap();
    let args = ["emit", "input.ll", "--emit", "c-abi", "-o", "package"];
    let run = Command::new(BIN)
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(!run.status.success());
    assert!(String::from_utf8_lossy(&run.stderr).contains("no eligible"));
    assert!(!root.join("package").exists());
    fs::write(
        &input,
        format!("{hidden}define i32 @visible() {{\n ret i32 7\n}}\n"),
    )
    .unwrap();
    ok(root, BIN, &args);
    assert_eq!(
        fs::read_to_string(root.join("package/exports.txt")).unwrap(),
        "3 remelt_call_visible\n"
    );
}
