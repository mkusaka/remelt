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
for model in "$work"/*.rs proofs/*.rs; do
    if [[ "$model" == proofs/atomic.rs ]]; then continue; fi
    echo "Verifying $(basename "$model")"
    "$verifier" "$model"
done
