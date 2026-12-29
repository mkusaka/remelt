#!/usr/bin/env bash
# Dedicated high-memory check of the complete Clang -O0 guest-stack execution.
# This runs independently from the ordinary Kani inventory as its own release gate.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z ${REMELT:-} ]]; then
    cargo build --offline --locked --bin remelt
    REMELT="${CARGO_TARGET_DIR:-target}/debug/remelt"
fi
compiler=$(realpath "$REMELT")
verifier=$(command -v "${KANI:-kani}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 - "$work/pair.c" <<'PY'
from pathlib import Path
import sys

# Use exactly the source whose full byte domain is independently checked.
script = Path("scripts/prove-c-pair.sh").read_text()
marker = "cat > pair.c <<'C'\n"
if script.count(marker) != 1:
    raise SystemExit("Review the C pair fixture location")
source, end, _ = script.split(marker, 1)[1].partition("\nC\n")
if not end or "#ifdef BRANCH" not in source:
    raise SystemExit("Review the C branch fixture")
Path(sys.argv[1]).write_text(source + "\n")
PY
cd "$work"
"${CLANG:-clang}" -O0 -DBRANCH -S -emit-llvm pair.c -o input.ll
grep -Fq 'br i1' input.ll
"$compiler" emit input.ll -o plain.rs
test "$(grep -Fc ' = m.alloc(1)' plain.rs)" = 3
cat > pair.rs <<'RS'
#![forbid(unsafe_code)]
mod plain;

#[kani::proof]
#[kani::unwind(5)]
fn pair_branch() {
    let x: u8 = kani::any();
    let y: u8 = kani::any();
    let args = [u64::from(x), u64::from(y)];
    let expected = u64::from(x.wrapping_add(y) ^ if x < y { 90 } else { 60 });
    assert_eq!(plain::run("pair", &args, 128), Ok(expected));
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse pair.rs 2>&1 | tee result.log
grep -Fq 'Checking harness pair_branch...' result.log
grep -Fq 'Complete - 1 successfully verified harnesses, 0 failures, 1 total.' result.log
