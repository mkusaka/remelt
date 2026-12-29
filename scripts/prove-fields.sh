#!/usr/bin/env bash
# Check constant field aliasing against a pure reference.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z ${REMELT:-} ]]; then
    cargo build --locked --bin remelt
    REMELT="${CARGO_TARGET_DIR:-target}/debug/remelt"
fi
compiler=$(realpath "$REMELT")
verifier=$(command -v "${KANI:-kani}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
llvm-as tests/fields.ll -o /dev/null
"$compiler" emit tests/fields.ll --opt -o "$work/fields.rs"
cd "$work"
if grep -q 'struct Machine' fields.rs; then
    echo "Expected all field accesses to be promoted" >&2
    exit 1
fi
cat >>fields.rs <<'RS'

#[kani::proof]
#[kani::unwind(12)]
fn promoted_fields_alias() {
    let x: u16 = kani::any();
    let y: u16 = kani::any();
    let fuel: u64 = kani::any();
    let r = run("fields", &[x.into(),y.into()],fuel);
    assert_eq!(r.ok(), (fuel>=13).then_some(u64::from((x^y).wrapping_add(y))));
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse fields.rs
