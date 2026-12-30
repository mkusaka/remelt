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
static uint32_t counter = 7;
uint32_t advance(uint32_t step) { return counter += step; }
uint32_t middle(uint16_t x, const uint8_t *p, uint32_t y) {
    return x * 257u + *p + y;
}
void last(uint8_t x, uint8_t y, uint8_t *p) { p[0] = x - y; }
uint8_t scatter(uint8_t *dst, uint8_t delta, const uint8_t *src, const uint8_t *readback) {
    *dst = *src + delta;
    return *readback;
}
uint8_t *shift_bytes(uint8_t *dst, const uint8_t *src, uint64_t n) {
    return __builtin_memmove(dst, src, n);
}
uint8_t *pass_through(uint8_t *p) { return p; }
uint8_t *foreign_result(uint8_t *p) {
    static uint8_t outside = 32;
    *p = 255;
    return &outside;
}
uint64_t nullable(const uint8_t *a, const uint8_t *b, uint64_t value) {
    return !a && b ? value : 0;
}
float direction(const uint8_t *a, float x, const uint8_t *b) {
    return a == b ? x : -x;
}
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
#include "remelt_sessions.h"
static uint64_t session;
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
    assert(remelt_region_call_scatter(1000, buffer, 0, 1, 1, 0).status == REMELT_TRAP);
    assert(remelt_buffer_free(buffer) == REMELT_TRAP);
    assert(remelt_buffer_free(local) == REMELT_OK);
#ifdef NATIVE
    uint64_t own = remelt_session_new();
    assert(own && own != session);
    assert(remelt_session_call_advance(session, 1000, 99).status == REMELT_TRAP);
    assert(remelt_session_free(session) == REMELT_TRAP);
    assert(remelt_session_call_advance(own, 1000, 1).value == 8);
    assert(remelt_session_free(own) == REMELT_OK);
#endif
    return 0;
}
#include "remelt_host.h"
#include <string.h>
uint8_t scatter(uint8_t *, uint8_t, const uint8_t *, const uint8_t *);
uint8_t *shift_bytes(uint8_t *, const uint8_t *, uint64_t);
static void check_host(void) {
    uint8_t a[9] = { 0, 1, 2, 3, 4, 5, 6, 7, 8 };
    uint8_t expected[9];
    const uint8_t b[9] = { 10, 20, 30, 40, 50, 60, 70, 80, 90 };
    struct remelt_span x = remelt_inout(a, sizeof a, 0);
    struct remelt_span y = remelt_input(b, sizeof b, 0);
    struct remelt_span end = remelt_input(b, sizeof b, sizeof b);
    assert(remelt_host_call_middle(1000, 2, y, 3).value == 2*257u + 10 + 3);
    assert(remelt_host_call_last(1000, 51, 9, x).status == REMELT_OK);
    assert(a[0] == 42);
    assert(remelt_host_call_last(1000, 1, 0, y).status == REMELT_TRAP);
    assert(remelt_host_call_middle(1000, 2, end, 3).status == REMELT_TRAP);
    assert(remelt_host_call_middle(1000, 2, remelt_null(), 3).status == REMELT_TRAP);
    assert(remelt_host_call_nullable(1000, remelt_null(), end, 123).value == 123);
    assert(remelt_host_call_direction(1000, x, 1.5f, x).value == 1.5f);
    assert(remelt_host_call_direction(1000, x, 1.5f, y).value == -1.5f);
    assert(remelt_host_call_pass_through(1000, end).value == b + sizeof b);
    struct remelt_host_pointer none = remelt_host_call_pass_through(1000, remelt_null());
    assert(none.status == REMELT_OK && none.value == NULL);
    assert(remelt_host_call_pass_through(1000, remelt_inout(a, 0, 0)).value == a);
    assert(remelt_host_call_pass_through(1000, remelt_input(b, 9, 10)).status == REMELT_TRAP);
    assert(remelt_host_call_pass_through(1000, remelt_input(NULL, 1, 0)).status == REMELT_TRAP);
    assert(remelt_host_call_pass_through(1000, remelt_input(b, UINT64_MAX, 0)).status == REMELT_TRAP);
    assert(remelt_host_call_direction(1000, x, 1.5f, remelt_input(a, 9, 1)).status == REMELT_TRAP);
    assert(remelt_host_call_direction(1000, x, 1.5f, remelt_inout(a, 8, 1)).status == REMELT_TRAP);
    assert(remelt_host_call_direction(1000, x, 1.5f, remelt_inout(a+1, 8, 1)).status == REMELT_TRAP);

    memcpy(expected, a, sizeof a);
    for (unsigned i=0; i<256; ++i) {
        struct remelt_span p = remelt_inout(a, sizeof a, i % 9);
        struct remelt_result_scatter s = remelt_host_call_scatter(1000, p, i, y, p);
        uint8_t v = scatter(expected + i%9, i, b, expected + i%9);
        assert(s.status == REMELT_OK && s.value == v);
        assert(memcmp(expected, a, sizeof a) == 0);
    }
    for (unsigned i=0; i<9; ++i) {
        struct remelt_span p = remelt_inout(a, sizeof a, i);
        struct remelt_host_pointer r = remelt_host_call_shift_bytes(1000, p, x, 9-i);
        assert(shift_bytes(expected + i, expected, 9-i) == expected + i);
        assert(r.status == REMELT_OK && r.value == a+i);
        assert(memcmp(expected, a, sizeof a) == 0);
    }
    struct remelt_host_pointer copied = remelt_host_call_shift_bytes(1000, x, y, 9);
    assert(copied.status == REMELT_OK && copied.value == a && !memcmp(a, b, 9));
    /* The first output write must roll back if another allocation traps. */
    assert(remelt_host_call_scatter(1000, x, 77, y, end).status == REMELT_TRAP);
    assert(remelt_host_call_scatter(0, x, 77, y, x).status == REMELT_OUT_OF_FUEL);
    assert(remelt_host_call_foreign_result(1000, x).status == REMELT_TRAP);
    /* Independent ranges must not become one linearly accessible array. */
    assert(remelt_host_call_shift_bytes(1000, x, y, 10).status == REMELT_TRAP);
    assert(!memcmp(a, b, 9));
    uint64_t occupied = remelt_buffer_new(4);
    assert(occupied && remelt_host_call_scatter(1000, x, 77, y, x).status == REMELT_TRAP);
    assert(remelt_buffer_size(occupied) == 4);
    /* Wire calls independently reject forged group numbers, aliases and extents. */
    struct remelt_wire_span first = {UINT64_C(1) << 32, 4};
    struct remelt_wire_span invalid = {UINT64_C(2) << 32, 4};
    assert(remelt_span_call_pass_through(1000, occupied, invalid).status == REMELT_TRAP);
    invalid.token = first.token;
    invalid.extent = 3;
    assert(remelt_span_call_direction(1000, occupied, first, 1.5f, invalid).status == REMELT_TRAP);
    assert(remelt_buffer_free(occupied) == REMELT_OK);
}
static void check_regions(void) {
    uint64_t id = remelt_buffer_new(4);
    uint8_t data[] = { 9, 10, 11, 12 };
    assert(id && remelt_buffer_copy_in(id, 0, data, sizeof data) == REMELT_OK);
    /* The readback pointer aliases the destination, so it must see the store. */
    struct remelt_result_scatter a = remelt_region_call_scatter(1000, id, 1, 30, 3, 1);
    assert(a.status == REMELT_OK && a.value == 42);
    assert(remelt_buffer_read(id, 1) == 42);
    /* A store followed by a load from one-past must roll back the store. */
    struct remelt_result_scatter b = remelt_region_call_scatter(1000, id, 1, 1, 0, 4);
    assert(b.status == REMELT_TRAP && b.value == 0);
    assert(remelt_region_call_scatter(0, id, 1, 1, 0, 2).status == REMELT_OUT_OF_FUEL);
    assert(remelt_buffer_read(id, 1) == 42);
    assert(remelt_region_call_scatter(1000, id, 1, 2, 1, 1).value == 44);
    assert(remelt_buffer_read(id, 1) == 44);
    /* One-past is valid for comparison. The next offset and overflow are invalid. */
    struct remelt_result_direction equal = remelt_region_call_direction(1000, id, 4, 1.25f, 4);
    assert(equal.status == REMELT_OK && equal.value == 1.25f);
    assert(remelt_region_call_direction(1000, id, 0, 1.25f, 4).value == -1.25f);
    assert(remelt_region_call_direction(1000, id, 5, 1.25f, 0).status == REMELT_TRAP);
    assert(remelt_region_call_direction(1000, id, 0, 1.25f, UINT64_MAX - 1).status == REMELT_TRAP);
    assert(REMELT_REGION_NULL == UINT64_MAX);
    struct remelt_result_nullable null = remelt_region_call_nullable(1000, id, REMELT_REGION_NULL, 0, UINT64_MAX);
    assert(null.status == REMELT_OK && null.value == UINT64_MAX);
    assert(remelt_region_call_direction(1000, id, 0, 1.25f, REMELT_REGION_NULL).value == -1.25f);
    assert(remelt_region_call_direction(1000, id, REMELT_REGION_NULL, 1.25f, REMELT_REGION_NULL).value == 1.25f);
    assert(remelt_region_call_scatter(1000, id, 1, 1, 0, REMELT_REGION_NULL).status == REMELT_TRAP);
    assert(remelt_buffer_read(id, 1) == 44);
    assert(remelt_region_call_scatter(1000, id, REMELT_REGION_NULL, 1, 0, 0).status == REMELT_TRAP);
    assert(remelt_buffer_read(id, REMELT_REGION_NULL) == -1);
    struct remelt_result_pass_through p = remelt_region_call_pass_through(1000, id, REMELT_REGION_NULL);
    assert(p.status == REMELT_OK && p.value == REMELT_REGION_NULL);
    p = remelt_region_call_pass_through(1000, id, 4);
    assert(p.status == REMELT_OK && p.value == 4);
    p = remelt_region_call_pass_through(1000, id, 0);
    assert(p.status == REMELT_OK && p.value == 0);
    struct remelt_result_foreign_result bad = remelt_region_call_foreign_result(1000, id, 1);
    assert(bad.status == REMELT_TRAP && bad.value == 0);
    assert(remelt_buffer_read(id, 1) == 44);
    assert(remelt_buffer_copy_in(id, 0, data, sizeof data) == REMELT_OK);
    struct remelt_result_shift_bytes moved = remelt_region_call_shift_bytes(1000, id, 1, 0, 3);
    assert(moved.status == REMELT_OK && moved.value == 1);
    assert(remelt_buffer_copy_out(id, 0, data, sizeof data) == REMELT_OK);
    assert(data[0] == 9 && data[1] == 9 && data[2] == 10 && data[3] == 11);
    moved = remelt_region_call_shift_bytes(1000, id, 0, moved.value, 3);
    assert(moved.status == REMELT_OK && moved.value == 0);
    assert(remelt_buffer_copy_out(id, 0, data, sizeof data) == REMELT_OK);
    assert(data[0] == 9 && data[1] == 10 && data[2] == 11 && data[3] == 11);
    assert(remelt_buffer_free(id) == REMELT_OK);
    assert(remelt_region_call_scatter(1000, id, 0, 0, 0, 0).status == REMELT_TRAP);
}
static void check_copies(void) {
    uint64_t id = remelt_buffer_new(35);
    assert(id && remelt_buffer_size(id) == 35);
    uint8_t input[36], output[36];
    for (unsigned i = 0; i < 36; ++i) input[i] = (uint8_t)(i * 199 + 129);
    for (unsigned length = 0; length <= 33; ++length) {
        for (unsigned i = 0; i < 36; ++i) output[i] = 0x55;
        assert(remelt_buffer_copy_in(id, 1, input + 1, length) == REMELT_OK);
        assert(remelt_buffer_copy_out(id, 1, output + 1, length) == REMELT_OK);
        for (unsigned i = 0; i < 36; ++i)
            assert(output[i] == ((i > 0 && i <= length) ? input[i] : 0x55));
    }
    assert(remelt_buffer_store(id, 1, 8, UINT64_C(0x8070605040302010)) == REMELT_OK);
    assert(remelt_buffer_load(id, 1, 8).value == UINT64_C(0x8070605040302010));
    assert(remelt_buffer_load(id, 1, 3).value == UINT64_C(0x302010));
    assert(remelt_buffer_read(id, 1) == 0x10 && remelt_buffer_read(id, 8) == 0x80);
    assert(remelt_buffer_store(id, 1, 0, 7) == REMELT_TRAP);
    assert(remelt_buffer_store(id, 1, 9, 7) == REMELT_TRAP);
    assert(remelt_buffer_store(id, 28, 8, 7) == REMELT_TRAP);
    assert(remelt_buffer_load(id, UINT64_MAX, 8).status == REMELT_TRAP);
    assert(remelt_buffer_load(id, 1, 9).value == 0);
    assert(remelt_buffer_copy_in(id, 35, NULL, 0) == REMELT_OK);
    assert(remelt_buffer_copy_out(id, 35, NULL, 0) == REMELT_OK);
    assert(remelt_buffer_copy_in(id, 0, NULL, 1) == REMELT_TRAP);
    assert(remelt_buffer_copy_out(id, 0, NULL, 1) == REMELT_TRAP);
    assert(remelt_buffer_copy_in(id, UINT64_MAX, input, 1) == REMELT_TRAP);
    assert(remelt_buffer_copy_in(id, 1, input, 35) == REMELT_TRAP);
    assert(remelt_buffer_load(id, 1, 8).value == UINT64_C(0x8070605040302010));
    output[0] = 0xff;
    assert(remelt_buffer_copy_out(id, 1, output, UINT64_MAX) == REMELT_TRAP);
    assert(output[0] == 0xff);
    assert(remelt_buffer_copy_in(id, 0, input, 35) == REMELT_OK);
    assert(remelt_buffer_call_update(1000, id, 34).status == REMELT_OK);
    assert(remelt_buffer_copy_out(id, 0, output, 35) == REMELT_OK);
    input[0]++;
    input[34] ^= 0x80;
    for (unsigned i = 0; i < 35; ++i) assert(output[i] == input[i]);
    assert(remelt_buffer_free(id) == REMELT_OK);
    assert(remelt_buffer_size(id) == UINT64_MAX);
    assert(remelt_buffer_copy_in(id, 0, NULL, 0) == REMELT_TRAP);
    assert(remelt_buffer_copy_out(id, 0, NULL, 0) == REMELT_TRAP);
}
int main(void) {
    check_host();
    check_regions();
    check_copies();
    assert(remelt_buffer_new(UINT64_MAX) == 0);
    buffer = remelt_buffer_new(2);
    assert(buffer != 0 && remelt_buffer_new(1) == 0);
    assert(remelt_buffer_read(buffer, 1) == 0);
    assert(remelt_buffer_read(buffer, UINT64_MAX) == -1);
    assert(remelt_buffer_write(buffer, 2, 0) == REMELT_TRAP);
    assert(remelt_buffer_call_last(1000, 50, 9, buffer).status == REMELT_OK);
    assert(remelt_buffer_read(buffer, 0) == 41);
    struct remelt_result_middle mid = remelt_buffer_call_middle(1000, 258, buffer, 9);
    assert(mid.status == REMELT_OK && mid.value == 258 * 257u + 41 + 9);
    assert(remelt_buffer_call_last(1, 0, 1, buffer).status == REMELT_OUT_OF_FUEL);
    assert(remelt_buffer_read(buffer, 0) == 41);
    assert(remelt_call_advance(1000, 3).value == 10);
    assert(remelt_call_advance(1000, 3).value == 10);
#ifdef NATIVE
    session = remelt_session_new();
    assert(session && session != buffer && remelt_session_new() == 0);
    assert(remelt_session_call_advance(session, 1000, 3).value == 10);
    assert(remelt_session_call_advance(buffer, 1000, 9).status == REMELT_TRAP);
    assert(remelt_buffer_free(session) == REMELT_TRAP);
#endif
    pthread_t worker;
    assert(pthread_create(&worker, NULL, other_thread, NULL) == 0);
    assert(pthread_join(worker, NULL) == 0);
#ifdef NATIVE
    assert(remelt_session_call_advance(session, 1000, 2).value == 12);
    assert(remelt_session_call_mul(session, 1000, 1.5f, -2.0f).value == -3.0f);
    assert(remelt_session_call_nothing(session, 1000).status == REMELT_OK);
    assert(remelt_session_call_quotient(session, 1000, 5, 0).status == REMELT_TRAP);
    struct remelt_result_advance closed = remelt_session_call_advance(session, 1000, 1);
    assert(closed.status == REMELT_TRAP && closed.value == 0);
    assert(remelt_session_free(session) == REMELT_OK);
    assert(remelt_session_free(session) == REMELT_TRAP);
    uint64_t fresh = remelt_session_new();
    assert(fresh && fresh != session);
    assert(remelt_session_call_advance(session, 1000, 2).status == REMELT_TRAP);
    assert(remelt_session_call_advance(fresh, 1000, 2).value == 9);
    assert(remelt_session_call_advance(fresh, 0, 1).status == REMELT_OUT_OF_FUEL);
    assert(remelt_session_call_advance(fresh, 1000, 1).status == REMELT_TRAP);
    assert(remelt_session_free(fresh) == REMELT_OK);
    assert(remelt_native_advance(3) == 10 && remelt_native_advance(3) == 10);
#endif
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
        let header = fs::read_to_string(root.join("package/remelt.h")).unwrap();
        assert!(header.contains("remelt_region_call_scatter(uint64_t fuel, uint64_t id, uint64_t offset0, uint8_t a1, uint64_t offset2, uint64_t offset3)"));
        for optional in ["remelt_native.h", "remelt_sessions.h", "remelt_aliases.h"] {
            let declarations = fs::read_to_string(root.join("package").join(optional)).unwrap();
            assert!(!declarations.contains("scatter"));
        }
        assert!(!text.contains("#[unsafe"));
        fs::write(
            root.join("include.cpp"),
            r#"#include "package/remelt_host.h"
int main() {
    uint8_t bytes[] = {1, 2};
    auto span = remelt_inout(bytes, sizeof bytes, 0);
    auto result = remelt_host_call_pass_through(100, span);
    return result.status || result.value != bytes;
}
"#,
        )
        .unwrap();
        ok(
            root,
            "clang",
            &[
                "-x",
                "c++",
                "-std=c++17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fsyntax-only",
                "include.cpp",
            ],
        );
        let define = if level == "-O2" {
            let shared = root.join("package/libremelt.so");
            fs::write(&shared, b"keep").unwrap();
            assert!(
                !Command::new("python3")
                    .current_dir(root)
                    .args(["package/build.py", "--shared"])
                    .output()
                    .unwrap()
                    .status
                    .success()
            );
            assert_eq!(fs::read(&shared).unwrap(), b"keep");
            assert!(!root.join("package/libremelt.a").exists());
            fs::remove_file(shared).unwrap();
            ok(
                root,
                "python3",
                &["package/build.py", "--native", "--sessions", "--shared"],
            );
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
        if level == "-O2" {
            fs::remove_file(root.join("package/libremelt.a")).unwrap();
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
                    "-Lpackage",
                    "-lremelt",
                    "-Wl,-rpath,$ORIGIN/package",
                    "-pthread",
                    "-ldl",
                    "-lm",
                    "-o",
                    "dynamic",
                ],
            );
            ok(root, "./dynamic", &[]);
        } else {
            assert!(!root.join("package/libremelt.so").exists());
        }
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
    let hidden = "define internal i32 @helper() {\n ret i32 0\n}\ndefine ptr @pointer(i64 %x) {\n ret ptr null\n}\ndefine i32 @has.dot() {\n ret i32 1\n}\ndefine ptr @missing() {\n ret ptr null\n}\n";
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
        "4 remelt_call_visible\n"
    );
}

#[test]
fn checked_read_uses_the_borrowed_fixed_arity_entry() {
    let dir = Fixture::new("borrow");
    let root = &dir.0;
    fs::write(
        root.join("read.ll"),
        r#"define i8 @read8(ptr %buf, i64 %offset) {
  %p = getelementptr i8, ptr %buf, i64 %offset
  %x = load i8, ptr %p, align 1
  ret i8 %x
}
define i64 @identity(i64 %x) {
  ret i64 %x
}
"#,
    )
    .unwrap();
    ok(
        root,
        BIN,
        &["emit", "read.ll", "--emit", "c-abi", "-o", "package"],
    );
    let rust = fs::read_to_string(root.join("package/lib.rs")).unwrap();
    assert!(rust.contains("remelt_stage(id, |bytes| Some(buffer_0(bytes,"));
    ok(root, "python3", &["package/build.py", "--sessions"]);
    fs::write(
        root.join("read.c"),
        r#"
#include "remelt_sessions.h"
#include <assert.h>
int main(void) {
    uint64_t id = remelt_buffer_new(2);
    uint64_t session = remelt_session_new();
    assert(id && session && session != id);
    assert(remelt_session_call_identity(session, 50, UINT64_MAX).value == UINT64_MAX);
    assert(remelt_buffer_write(id, 1, 234) == REMELT_OK);
    assert(remelt_buffer_call_read8(100, id, 1).value == 234);
    assert(remelt_buffer_call_read8(0, id, 1).status == REMELT_OUT_OF_FUEL);
    assert(remelt_buffer_call_read8(100, id, 2).status == REMELT_TRAP);
    assert(remelt_buffer_call_read8(100, session, 1).status == REMELT_TRAP);
    assert(remelt_buffer_read(id, 1) == 234);
    assert(remelt_session_free(session) == REMELT_OK);
    assert(remelt_buffer_free(id) == REMELT_OK);
}
"#,
    )
    .unwrap();
    ok(
        root,
        "clang",
        &[
            "-std=c11",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-fuse-ld=mold",
            "-Ipackage",
            "read.c",
            "package/libremelt.a",
            "-pthread",
            "-ldl",
            "-lm",
            "-o",
            "read",
        ],
    );
    ok(root, "./read", &[]);
}

#[test]
fn register_only_calls_preserve_pointer_and_scalar_order() {
    let dir = Fixture::new("position");
    let root = &dir.0;
    for (name, body) in [
        (
            "scalar",
            "%v = sub i64 %x, %y\n %r = add i64 %token, %v\n ret i64 %r",
        ),
        (
            "dag",
            "%c = icmp ugt i64 %x, %y\n br i1 %c, label %ok, label %fail\nok:\n %v = sub i64 %x, %y\n %r = add i64 %token, %v\n ret i64 %r\nfail:\n ret i64 %token",
        ),
    ] {
        let ir = format!(
            "define i64 @probe(i64 %x, ptr %p, i64 %y) {{\n %token = ptrtoint ptr %p to i64\n {body}\n}}\n"
        );
        fs::write(root.join("input.ll"), ir).unwrap();
        ok(
            root,
            BIN,
            &["emit", "input.ll", "--emit", "c-abi", "-o", name],
        );
        let mut rust = fs::read_to_string(root.join(name).join("lib.rs")).unwrap();
        assert!(!rust.contains("struct Machine"), "{name}");
        rust.push_str(
            r#"
fn main() {
    let mut bytes = [17u8, 33];
    let expected = (1u64 << 32) + 11;
    assert_eq!(run_with_buffer_at::<1>("probe",&mut bytes,&[20,9],100), Ok(expected));
    assert!(run_with_buffer_at::<3>("probe",&mut bytes,&[20,9],100).is_err());
    assert_eq!(bytes, [17, 33]);
    let handle = remelt_bridge_new_export(2);
    let actual = remelt_bridge_0_export(100,20,handle,9);
    assert_eq!((actual.status,actual.value),(0,expected));
    let span = RemeltWireSpan { token: (1u64 << 32) + 2, extent: 2 };
    let positioned = remelt_bridge_0_span(100,handle,20,span,9);
    assert_eq!((positioned.status,positioned.value),(0,expected + 2));
    let invalid = RemeltWireSpan { token: span.token + 1, ..span };
    assert_eq!(remelt_bridge_0_span(100,handle,20,invalid,9).status,2);
    assert_eq!(remelt_bridge_0_span(1,handle,20,span,9).status,1);
    assert_eq!(remelt_bridge_free_export(handle),0);
}
"#,
        );
        fs::write(root.join("consumer.rs"), rust).unwrap();
        ok(
            root,
            "rustc",
            &[
                "--edition=2024",
                "-Clink-arg=-fuse-ld=mold",
                "-Funsafe-code",
                "consumer.rs",
                "-o",
                "consumer",
            ],
        );
        ok(root, "./consumer", &[]);
    }
}
