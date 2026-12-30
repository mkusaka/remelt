#!/usr/bin/env bash
# Keep verifier execution separate from reading the evidence inventory.
set -euo pipefail
cd "$(dirname "$0")/.."
verifier=$(command -v "${VERUS:-verus}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 proofs/pack.py > "$work/pack.rs"
python3 proofs/runtime.py > "$work/runtime.rs"
python3 proofs/limits.py > "$work/limits.rs"
python3 proofs/dispatch.py > "$work/dispatch.rs"
python3 proofs/address.py > "$work/address.rs"
python3 proofs/locate.py > "$work/locate.rs"
python3 proofs/global.py > "$work/global.rs"
python3 proofs/parser.py > "$work/parser.rs"
python3 proofs/decimal.py > "$work/decimal.rs"
python3 proofs/fpclass.py > "$work/fpclass.rs"
python3 proofs/optimize.py > "$work/optimize.rs"
python3 proofs/recursive.py > "$work/recursive.rs"
python3 proofs/labels.py > "$work/labels.rs"
python3 proofs/variadic.py > "$work/variadic.rs"
python3 proofs/leaf.py > "$work/leaf.rs"
python3 proofs/position.py > "$work/position.rs"
for model in "$work"/*.rs proofs/*.rs; do
    if [[ "$model" == proofs/atomic.rs || "$model" == proofs/intrinsics.rs ]]; then continue; fi
    echo "Verifying $(basename "$model")" | tee -a "$work/results"
    "$verifier" "$model" 2>&1 | tee -a "$work/results"
done
python3 scripts/check-proof-results.py verus "$work/results"
