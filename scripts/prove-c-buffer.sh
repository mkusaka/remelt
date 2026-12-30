#!/usr/bin/env bash
# Check emitted C inline helpers against an independent scalar word contract.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z ${REMELT:-} ]]; then
    cargo build --locked --bin remelt
    REMELT="${CARGO_TARGET_DIR:-target}/debug/remelt"
fi
compiler=$(realpath "$REMELT")
records=$(realpath proofs/integer_records.py)
home="${KANI_HOME:-$HOME/.kani}"
if [[ -z ${CBMC:-} ]]; then
    for path in "$home/kani-0.69.0/bin/cbmc" "$home/bin/cbmc"; do
        if [[ -x $path ]]; then CBMC=$path; break; fi
    done
fi
verifier=$(command -v "${CBMC:-cbmc}") || {
    echo 'Install Kani 0.69.0 or set CBMC to the CBMC 6.11.0 executable.' >&2
    exit 1
}
verifier=$(realpath "$verifier")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
cat > api.ll <<'IR'
define i8 @load(ptr %p) {
  %byte = load i8, ptr %p
  ret i8 %byte
}
IR
"$compiler" emit api.ll --emit c-abi -o generated
cat > copy.c <<'C'
#include "generated/remelt.h"
#include <assert.h>

enum { CAPACITY = 9 };
static uint8_t staged[CAPACITY];
extern uint64_t nondet_u64(void);
extern uint8_t nondet_byte(void);

uint64_t remelt_buffer_size(uint64_t id) {
    return id == 1 ? CAPACITY : UINT64_MAX;
}

uint32_t remelt_buffer_store(uint64_t id, uint64_t offset, uint8_t count, uint64_t value) {
    assert(id == 1 && count && count <= 8 && offset < CAPACITY && count <= CAPACITY - offset);
    for (uint8_t i = 0; i < count; ++i) staged[offset + i] = (uint8_t)(value >> (8 * i));
    return REMELT_OK;
}

struct remelt_buffer_word remelt_buffer_load(uint64_t id, uint64_t offset, uint8_t count) {
    assert(id == 1 && count && count <= 8 && offset < CAPACITY && count <= CAPACITY - offset);
    uint64_t word = 0;
    for (uint8_t i = 0; i < count; ++i) word |= (uint64_t)staged[offset + i] << (8 * i);
    return (struct remelt_buffer_word){ REMELT_OK, word };
}

int main(void) {
    uint64_t id = nondet_u64(), offset = nondet_u64(), n = nondet_u64();
    uint8_t input[CAPACITY], output[CAPACITY];
    _Bool null = nondet_byte() != 0;
    for (unsigned i = 0; i < CAPACITY; ++i) {
        input[i] = nondet_byte();
        output[i] = 0xa5;
    }
    _Bool valid = id == 1 && offset <= CAPACITY && n <= CAPACITY - offset && (!n || !null);
    uint32_t expect = valid ? REMELT_OK : REMELT_TRAP;
    assert(remelt_buffer_copy_in(id, offset, null ? (uint8_t *)0 : &input[0], n) == expect);
    assert(remelt_buffer_copy_out(id, offset, null ? (uint8_t *)0 : &output[0], n) == expect);
    for (unsigned i = 0; i < CAPACITY; ++i) {
        assert(output[i] == (valid && i < n ? input[i] : 0xa5));
        assert(staged[i] == (valid && i >= offset && i - offset < n ? input[i - offset] : 0));
    }
    return 0;
}
C
python3 - "$verifier" <<'PY'
import json
from pathlib import Path
import subprocess
import sys

# Exact property IDs for CBMC 6.11.0 with the default checks plus unsigned overflow.
expected = set()

def require(function, counts):
    for kind, count in counts.items():
        start = 0 if kind == "unwind" else 1
        expected.update(f"{function}.{kind}.{i}" for i in range(start, start + count))

require("main", {"array_bounds": 6, "overflow": 5, "assertion": 4})
for op in ("copy_in", "copy_out"):
    require("remelt_buffer_" + op, {"overflow": 5, "pointer_dereference": 6,
                                   "undefined-shift": 2, "unwind": 2})
for op in ("load", "store"):
    require("remelt_buffer_" + op, {"overflow": 4, "array_bounds": 1,
                                   "undefined-shift": 2, "unwind": 1, "assertion": 1})

def check(failures):
    run = subprocess.run([
        sys.argv[1], "copy.c", "--unwinding-assertions", "--unwind", "10",
        "--unwindset", "remelt_buffer_copy_in.1:3,remelt_buffer_copy_out.1:3",
        "--unsigned-overflow-check", "--json-ui",
    ], stdout=subprocess.PIPE, check=False)
    events = json.loads(run.stdout)
    totals = [e["cProverStatus"] for e in events if "cProverStatus" in e]
    if run.returncode != (10 if failures else 0) or totals != (["failure"] if failures else ["success"]):
        raise SystemExit("Unexpected CBMC outcome")
    rows = [p for e in events for p in e.get("result", [])]
    actual = {p["property"]: p["status"] for p in rows}
    wanted = {key: "FAILURE" if key in failures else "SUCCESS" for key in expected}
    if len(rows) != len(expected) or actual != wanted:
        raise SystemExit(f"Unexpected CBMC properties: {sorted(actual.items() ^ wanted.items())}")

check(set())
print(f"Verified {len(expected)} C buffer properties")
header = Path("generated/remelt.h")
source = header.read_text()
needle = "(uint64_t)src[i]"
if source.count(needle) != 1:
    raise SystemExit("Review C copy negative control")
header.write_text(source.replace(needle, "(uint64_t)(src[i] ^ 1u)"))
check({"main.assertion.3", "main.assertion.4"})
print("Negative control failed exactly the staging and round-trip assertions")
PY
python3 -B "$records" "$compiler" "$verifier"
python3 -B "$(dirname "$records")/element_count.py" "$compiler" "$verifier"
