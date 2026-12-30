"""Check element-count guards in an emitted C binding without reading host memory."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from integer_records import check

HARNESS = r"""
#include <stdlib.h>
#include <assert.h>
#include "package/remelt_host.h"
extern unsigned long nondet_count(void);
extern _Bool nondet_bool(void);
static unsigned long count;
static const int *source;
static _Bool called;

static inline struct remelt_result_last capture(uint64_t fuel, struct remelt_span bytes, uint64_t n) {
    assert(!called);
    called = 1;
    assert(fuel == 1000000 && count == n);
    assert(bytes.base == (const uint8_t *)source && bytes.output == NULL && bytes.offset == 0);
    assert(!source || count <= 4194304);
    assert(bytes.length == (source ? count * 4 : 0));
    return (struct remelt_result_last){REMELT_OK, 123};
}

#define abort() do { assert(source && count > 4194304 && !called); __CPROVER_assume(0); } while(0)
#define remelt_host_call_last capture
#include "package/remelt_bindings.h"

int main(void) {
    int marker = 0;
    source = nondet_bool() ? &marker : NULL;
    count = nondet_count();
    int result = last(source, count);
    assert(called && result == 123);
}
"""

EXPECTED = {
    *(f"capture.assertion.{i}" for i in range(1, 6)),
    "capture.overflow.1", "main.assertion.1",
    "remelt_bound_last.assertion.1", "remelt_bound_last.assertion.2",
    "remelt_bound_last.overflow.1",
}


def verify_wrapper(directory, compiler, verifier, harness, expected, mutations):
    subprocess.run([compiler, "emit", "fixture.ll", "--emit", "c-abi", "-o", "package"],
                   cwd=directory, check=True)
    subprocess.run([sys.executable, "package/bindings.py", "api.h", "profile.json",
                    "--clang", os.environ.get("CLANG", "clang")], cwd=directory, check=True)
    (directory / "check.c").write_text(harness)
    header = directory / "package/remelt_bindings.h"
    source = header.read_text()
    check(directory, verifier, set(), expected)
    for before, after, failure in mutations:
        if source.count(before) != 1:
            sys.exit(f"Review array binding mutation site: {before}")
        header.write_text(source.replace(before, after))
        check(directory, verifier, {failure}, expected)


def verify(directory, compiler, verifier):
    (directory / "fixture.ll").write_text("""define i32 @last(ptr %p, i64 %n) {
  ret i32 0
}
""")
    (directory / "api.h").write_text("int last(const int *, unsigned long);\n")
    (directory / "profile.json").write_text('{"last":{"elements":{"0":{"arg":1}}}}')
    verify_wrapper(directory, compiler, verifier, HARNESS, EXPECTED, [
        ("a0 && (uint64_t)a1", "(uint64_t)a1", "remelt_bound_last.assertion.1"),
        ("a1 > UINT64_C", "a1 >= UINT64_C", "remelt_bound_last.assertion.1"),
        ("16777216", "16777220", "capture.assertion.4"),
        ("a1 * sizeof *a0", "a1 * 2", "capture.assertion.5"),
    ])
    print(f"Verified {len(EXPECTED)} element-count properties and four mutations")


POINT_HARNESS = r"""
#include <stdlib.h>
#include <assert.h>
#include "package/remelt_host.h"
extern unsigned nondet_offset(void);
extern _Bool nondet_bool(void);
static unsigned offset;
static uint8_t *base;
static _Bool null_result;

static inline struct remelt_host_pointer capture(uint64_t fuel, struct remelt_span bytes) {
    assert(fuel == 1000000);
    assert(bytes.base == base && bytes.output == base);
    assert(bytes.length == 24 && bytes.offset == 0);
    return (struct remelt_host_pointer){REMELT_OK, null_result ? NULL : base + offset};
}
#define abort() do { assert(!null_result && (offset > 24 || offset % 8)); __CPROVER_assume(0); } while(0)
#define remelt_host_call_select_point capture
#include "package/remelt_bindings.h"

int main(void) {
    Point records[4] = {0};
    base = (uint8_t *)&records;
    __CPROVER_assume((uintptr_t)base % 4 == 0);
    offset = nondet_offset();
    __CPROVER_assume(offset <= 32);
    null_result = nondet_bool();
    Point *result = select_point(records);
    assert(null_result || (offset <= 24 && offset % 8 == 0));
    assert((uint8_t *)result == (null_result ? NULL : base + offset));
}
"""

POINT_PROPERTIES = {
    *(f"capture.assertion.{i}" for i in range(1, 4)),
    *(f"main.assertion.{i}" for i in range(1, 3)),
    *(f"remelt_bound_select_point.assertion.{i}" for i in range(1, 7)),
    *(f"remelt_bound_select_point.overflow.{i}" for i in range(1, 3)),
}


def verify_points(directory, compiler, verifier):
    (directory / "fixture.ll").write_text("""define ptr @select_point(ptr %p) {
  ret ptr %p
}
""")
    (directory / "api.h").write_text("typedef struct { int x,y; } Point; Point *select_point(Point *);\n")
    (directory / "profile.json").write_text('{"select_point":{"elements":{"0":3},"result":0}}')
    verify_wrapper(directory, compiler, verifier, POINT_HARNESS, POINT_PROPERTIES, [
        ("distance > s0.length", "distance >= s0.length", "remelt_bound_select_point.assertion.4"),
        ("distance % sizeof *a0", "distance % 4", "main.assertion.1"),
        ("s0.output + distance", "s0.output + 0", "main.assertion.2"),
    ])
    print(f"Verified {len(POINT_PROPERTIES)} typed pointer properties and three mutations")


if __name__ == "__main__":
    for suite in (verify, verify_points):
        with tempfile.TemporaryDirectory() as tmp:
            suite(Path(tmp), *sys.argv[1:])
