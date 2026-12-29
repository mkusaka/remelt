#!/usr/bin/env bash
# Check the runtime in isolation with an installed standalone Kani verifier.
set -euo pipefail
verifier=$(command -v "${KANI:-kani}")
verifier=$(realpath "$verifier")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root=$(cd "$(dirname "$0")/.." && pwd)
cp "$root/src/runtime.rs" "$root/src/proofs.rs" "$work/"
cd "$work"
printf 'mod runtime;\nmod proofs;\n' > check.rs
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse "$@" check.rs
