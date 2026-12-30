#!/usr/bin/env bash
# Z3 is supplied by the pinned Verus archive in CI.
set -euo pipefail
cd "$(dirname "$0")/.."
solver=$(command -v "${Z3:-z3}")
export Z3="$solver"
cargo build --offline --locked --bin remelt
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
python3 -B proofs/controls.py "$solver"
python3 -B proofs/byte_steps.py "$solver"
python3 -B proofs/buffer_import.py "$solver"
python3 -B proofs/region.py "$solver"
python3 -B proofs/pair_steps.py "$remelt" "$solver"
python3 -B proofs/pair_span.py "$remelt" "$solver"
python3 -B proofs/unary.py "$remelt" "$solver"
python3 -B proofs/float.py "$remelt" "$solver"
python3 -B proofs/pointer_cmp.py "$solver"
python3 -B proofs/address_index.py "$remelt" "$solver"
python3 -B proofs/copy_prefix.py "$solver"
python3 -B proofs/loop_slots.py "$solver"
python3 -B proofs/saved_location.py "$solver"
python3 -B proofs/conversions.py "$solver"
python3 -B proofs/decimal_prefix.py "$solver"
python3 -B proofs/roundtrip.py "$remelt"
python3 -B proofs/division_identity.py "$remelt"
bash scripts/prove-atomic.sh
bash scripts/prove-intrinsics.sh
python3 -B proofs/scalar.py "$remelt" "$solver"
python3 -B proofs/wide.py "$remelt" "$solver"
python3 -B proofs/wide_memory.py "$remelt" "$solver"
python3 -B proofs/windows.py "$solver"
python3 -B proofs/vector_phi.py "$remelt" "$solver"
python3 -B proofs/pointer_mask.py "$remelt" "$solver"
python3 -B proofs/byte_fields.py "$remelt" "$solver"
python3 -B proofs/relative.py "$remelt" "$solver"
python3 -B proofs/validate.py "$remelt" "$solver"
python3 -B proofs/stack.py "$solver"
python3 -B proofs/order.py "$solver"
python3 -B proofs/heapsort.py "$solver"
python3 -B proofs/heap_resize.py "$solver"
python3 -B proofs/unwind.py "$solver"
python3 -B proofs/saturating_shift.py "$solver"
