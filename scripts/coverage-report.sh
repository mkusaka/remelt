#!/usr/bin/env bash
# Read a completed Linux Ohm branch-instrumented test run.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${LLVM_BIN:?Set LLVM_BIN to the matching llvm-tools bin directory}"
: "${CARGO_TARGET_DIR:?Set CARGO_TARGET_DIR to an isolated Ohm build directory}"
profiles=${1:?Provide the directory containing raw profiles}
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
objects=()
sources=()
for file in "$CARGO_TARGET_DIR"/debug/build/remelt/*/out/*; do
    if [[ -f $file && -x $file ]]; then objects+=(-object "$file"); fi
done
for file in src/*.rs src/driver/*.rs; do
    case $file in src/*_tests.rs|src/properties.rs|src/proofs.rs|src/borrowed.rs|src/leaf.rs|src/leaf_index.rs|src/driver/abi_atomic.rs|src/driver/abi_buffer.rs|src/driver/abi_handle.rs|src/driver/abi_session.rs|src/driver/abi_span_machine.rs|src/driver/abi_span_pure.rs|src/driver/abi_spans.rs) continue;; esac
    sources+=("$file")
done
(( ${#objects[@]} >= 2 )) || { echo 'No Ohm test executables' >&2; exit 1; }
"$LLVM_BIN/llvm-profdata" merge -sparse "$profiles"/*.profraw -o "$out/all.profdata"
args=("${objects[@]:1}" -instr-profile="$out/all.profdata" "${sources[@]}")
"$LLVM_BIN/llvm-cov" export -summary-only "${args[@]}" > "$out/summary.json"
python3 - "$out/summary.json" "${sources[@]}" <<'PY'
import json
from pathlib import Path
import sys

data, = json.loads(Path(sys.argv[1]).read_text())["data"]
sources = {Path(p).resolve() for p in sys.argv[2:]}
observed = {Path(row["filename"]).resolve() for row in data["files"]}
missing = sources - observed
if missing:
    print("No counters:", ", ".join(str(p.relative_to(Path.cwd())) for p in sorted(missing)))
failed = bool(missing)
for field, target in [("lines", 95), ("branches", 90)]:
    stats = data["totals"][field]
    hit, total = stats["covered"], stats["count"]
    if total == 0:
        sys.exit(f"No {field} measured")
    print(f"{field}: {hit}/{total} ({100*hit/total:.2f}%), target {target}%")
    failed |= 100 * hit < target * total
for row in data["files"]:
    s = row["summary"]
    print(Path(row["filename"]).name, *(f"{key} missed {s[key]['count']-s[key]['covered']}"
                                         for key in ["lines", "branches"]))
sys.exit(int(failed))
PY
