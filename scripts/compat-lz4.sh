#!/usr/bin/env bash
# Translate two public sizing functions and compare to the complete native LZ4 unit.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/reuse-compat-rust.sh
revision=ebb370ca83af193212df4dcbadcc5d87bc0de2f0
if [[ -n ${LZ4_DIR:-} ]]; then LZ4_DIR=$(realpath "$LZ4_DIR"); fi
: "${CLANG:=clang}"
: "${LLVM_EXTRACT:=llvm-extract}"
for tool in "$CLANG" "$LLVM_EXTRACT" mold rustc cargo sha256sum; do
    command -v "$tool" >/dev/null || { echo "Missing tool: $tool" >&2; exit 1; }
done
cargo build --offline --locked --quiet --bin remelt
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
cat > manifest <<'DIGEST'
9396f7de527bc8435de9c7569fb7998e56545a84b4f3c2d808c0235c01774539  lz4.c
26b82efc53d1570f3b54eef02e9c4764c1ad374ff03cac04e2ced5ea4d4c552f  lz4.h
DIGEST
while read -r _ file; do
    if [[ -n ${LZ4_DIR:-} ]]; then
        cp "$LZ4_DIR/$file" "$file"
    else
        curl -fsSL --retry 2 --max-time 60 \
            "https://raw.githubusercontent.com/lz4/lz4/$revision/lib/$file" -o "$file"
    fi
done < manifest
sha256sum --check --status manifest || { echo 'LZ4 digest mismatch' >&2; exit 1; }

cat > driver.c <<'C'
#include "lz4.h"
#include <limits.h>
#include <stdio.h>
static void sample(int n) {
    printf("%d %d %d\n", n, LZ4_compressBound(n), LZ4_decoderRingBufferSize(n));
}
int main(void) {
    for (int n=-32; n<=65535; ++n) sample(n);
    for (int delta=-256; delta<=256; ++delta) sample(LZ4_MAX_INPUT_SIZE+delta);
    for (unsigned i=0; i<4096; ++i) sample((int)((i*2654435761u) & INT_MAX));
    sample(INT_MIN);
    sample(INT_MAX);
}
C
"$CLANG" -O2 -fuse-ld=mold lz4.c driver.c -o native
./native > expected

cat > check.rs <<'RS'
#![forbid(unsafe_code)]
type Entry = fn(&str, &[u64], u64) -> Result<u64, String>;
const FUNCTIONS: [&str; 2] = ["LZ4_compressBound", "LZ4_decoderRingBufferSize"];
fn main() {
    let text=std::fs::read_to_string("expected").unwrap();
    let cases: Vec<_> = text.lines().map(|line| {
        let mut columns = line.split_whitespace().map(|s| s.parse::<i32>().unwrap());
        let input = columns.next().unwrap();
        let answers = [columns.next().unwrap(), columns.next().unwrap()];
        assert!(columns.next().is_none());
        (input, answers)
    }).collect();
    assert_eq!(cases.len(),70179);
    assert_eq!(CHECKS.len(),12);
    for &(label, execute) in CHECKS {
        for &(input, answers) in &cases {
            for (name, answer) in FUNCTIONS.iter().zip(answers) {
                let result = execute(name, &[u64::from(input as u32)], 2000).unwrap();
                assert_eq!(result, u64::from(answer as u32), "{label}: {name}({input})");
            }
        }
        println!("LZ4 {label} passed {} calls", cases.len()*FUNCTIONS.len());
    }
}
RS
for level in 0 1 2 3 s z; do
    echo "Extracting LZ4 functions at -O$level"
    "$CLANG" "-O$level" -S -emit-llvm lz4.c -o full.ll
    "$LLVM_EXTRACT" -S --func=LZ4_compressBound --func=LZ4_decoderRingBufferSize full.ll -o sizing.ll
    for mode in default optimized; do
        flags=()
        if [[ $mode == optimized ]]; then flags+=(--opt); fi
        id="level_${level}_$mode"
        "$remelt" emit sizing.ll "${flags[@]}" -o "$id.rs"
        declare_compat_module "$id" >> check.rs
        printf '("-O%s %s", %s::run),\n' "$level" "$mode" "$id" >> entries
    done
done
echo 'const CHECKS: &[(&str, Entry)] = &[' >> check.rs
cat entries >> check.rs
echo '];' >> check.rs
rustc --edition=2024 -Dwarnings -O -C link-arg=-fuse-ld=mold check.rs -o check
./check
