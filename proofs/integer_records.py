"""Check emitted single-register C wrappers against arbitrary words in CBMC."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


HARNESS = r"""
#include <stdlib.h>
#include <stdint.h>
#include <assert.h>
static uint32_t status;
static unsigned calls;
#define abort() do { assert(status != 0 && calls == 1); __CPROVER_assume(0); } while (0)
#include "package/remelt_bindings.h"

extern WORD nondet_word(void);
extern uint32_t nondet_status(void);
static WORD expected, returned;

struct remelt_result_identity remelt_call_identity(uint64_t fuel, WORD word) {
    assert(calls == 0);
    ++calls;
    assert(fuel == 1000000);
    assert(word == expected);
    return (struct remelt_result_identity){status, returned};
}

int main(void) {
    expected = nondet_word();
    returned = nondet_word();
    status = nondet_status();
    Pair arg = {(SIGNED)expected, (UNSIGNED)(expected >> BITS)};
    Pair result = identity(arg);
    assert(calls == 1);
    assert(status == 0);
    assert((UNSIGNED)result.low == (UNSIGNED)returned);
    assert(result.high == (returned >> BITS));
}
"""


def properties():
    # Pin the complete property set, including both memcpy preconditions.
    counts = {
        "main.assertion": 4,
        "memcpy.pointer": 4,
        "memcpy.pointer_arithmetic": 8,
        "remelt_bound_identity.precondition_instance": 6,
        "remelt_bound_identity.assertion": 1,
        "remelt_call_identity.assertion": 3,
        "remelt_call_identity.overflow": 1,
    }
    return {f"{prefix}.{i}" for prefix, count in counts.items() for i in range(1, count + 1)}


def check(directory, verifier, failures, expected):
    run = subprocess.run([verifier, "check.c", "-I.", "--unwind", "10",
                          "--unwinding-assertions", "--unsigned-overflow-check", "--json-ui"],
                         cwd=directory, stdout=subprocess.PIPE, check=False)
    events = json.loads(run.stdout)
    totals = [e["cProverStatus"] for e in events if "cProverStatus" in e]
    if run.returncode != (10 if failures else 0) or totals != (["failure"] if failures else ["success"]):
        sys.exit(f"Unexpected CBMC outcome for generated wrapper: {totals}")
    rows = [p for e in events for p in e.get("result", [])]
    got = {p["property"]: p["status"] for p in rows}
    wanted = {key: "FAILURE" if key in failures else "SUCCESS" for key in expected}
    if len(rows) != len(wanted) or got != wanted:
        sys.exit(f"Unexpected wrapper properties: {sorted(got.items() ^ wanted.items())}")


def verify(directory, bits, compiler, verifier):
    clang = os.environ.get("CLANG", "clang")
    (directory / "api.h").write_text(f"""#include <stdint.h>
typedef struct {{ int{bits}_t low; uint{bits}_t high; }} Pair;
Pair identity(Pair);
""")
    (directory / "unit.c").write_text('#include "api.h"\nPair identity(Pair x) { return x; }\n')
    subprocess.run([clang, "-std=c11", "-O0", "-S", "-emit-llvm", "unit.c", "-o", "unit.ll"],
                   cwd=directory, check=True)
    subprocess.run([compiler, "emit", "unit.ll", "--emit", "c-abi", "-o", "package"],
                   cwd=directory, check=True)
    (directory / "profile.json").write_text('{"identity":{}}')
    subprocess.run([sys.executable, "package/bindings.py", "api.h", "profile.json", "--clang", clang],
                   cwd=directory, check=True)
    word = f"uint{2*bits}_t"
    harness = HARNESS.replace("WORD", word).replace("UNSIGNED", f"uint{bits}_t")
    harness = harness.replace("SIGNED", f"int{bits}_t").replace("BITS", str(bits))
    (directory / "check.c").write_text(harness)
    header = directory / "package/remelt_bindings.h"
    source = header.read_text()
    check(directory, verifier, set(), properties())
    # Mutate each direction independently. A corrupted packed argument must
    # fail at the stub, even if unpacking the separate result is correct.
    for before, after, failures in [
        (", word0);", ", word0 ^ 1u);", {"remelt_call_identity.assertion.3"}),
        ("result_word = r.value;", "result_word = r.value ^ 1u;", {"main.assertion.3"}),
        ("result_word = r.value;", f"result_word = r.value ^ (({word})1 << {bits});",
         {"main.assertion.4"}),
        ("r.status != REMELT_OK", "r.status == REMELT_OK",
         {"main.assertion.2", "remelt_bound_identity.assertion.1"}),
    ]:
        if source.count(before) != 1:
            sys.exit(f"Review record mutation site: {before}")
        header.write_text(source.replace(before, after))
        check(directory, verifier, failures, properties())
    print(f"Verified {len(properties())} emitted C properties for {2*bits}-bit words and four mutations")


if __name__ == "__main__":
    for width in (8, 16, 32):
        with tempfile.TemporaryDirectory() as tmp:
            verify(Path(tmp), width, *sys.argv[1:])
