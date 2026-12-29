#!/usr/bin/env bash
# For one writer in a trusted, private build directory. Never replace an output.
set -euo pipefail
if (( $# != 2 )); then
    echo "Usage: bash scripts/reuse-generated.sh INPUT.ll OUTPUT.rs" >&2
    exit 2
fi
input=$1
out=$2
compiler=${REMELT:-remelt}
if [[ -L $out || ( -e $out && ! -f $out ) ]]; then
    echo "Expected an ordinary generated file" >&2
    exit 1
fi
if [[ -f $out ]]; then
    # A failed check also covers unreadable files and invalid input. Fail closed.
    "$compiler" emit "$input" --opt --check-output "$out"
    echo "Reused identical Rust"
else
    "$compiler" emit "$input" --opt -o "$out"
    echo "Created Rust"
fi
