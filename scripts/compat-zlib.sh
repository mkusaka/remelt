#!/usr/bin/env bash
# Test pinned zlib Adler-32 against native C and a byte-at-a-time Rust oracle.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/reuse-compat-rust.sh
if (( $# == 0 )); then set -- 0 1 2 3 s z; fi
levels=()
for option in "$@"; do
    level=${option#-O}
    case "$level" in
        0|1|2|3|s|z) levels+=("$level") ;;
        *) echo 'Use Clang levels 0, 1, 2, 3, s or z' >&2; exit 2 ;;
    esac
done

revision=51b7f2abdade71cd9bb0e7a373ef2610ec6f9daf
if [[ -n ${ZLIB_DIR:-} ]]; then ZLIB_DIR=$(realpath "$ZLIB_DIR"); fi
cargo build --locked --offline --quiet --bin remelt
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
mkdir zlib
(
    cd zlib
    cat > manifest <<'DIGEST'
9cd1443a24ff2a3053961695bd432035c58347386a420d3388232376ebabe211  adler32.c
716fa648aca1bb06c219d7b97ad4846d8479206143bc39557bfd8283f5783e04  gzguts.h
f5134250a67d57459234b63858f0d9d3ef8dcc48e9e1028d3f4fdcf6eae677ae  zconf.h
8a5579af72ea4f427ff00a4150f0ccb3fc5c1e4379f726e101133b1ab9fc600c  zlib.h
dddb2dc7a1dc339ecf2c8e089b366f08bb731c0839c7110240d17ce731bb4fea  zutil.h
DIGEST
    while read -r _ file; do
        if [[ -n ${ZLIB_DIR:-} ]]; then
            cp "$ZLIB_DIR/$file" "$file"
        else
            curl -fsSL --max-time 60 --retry 2 \
                "https://raw.githubusercontent.com/madler/zlib/$revision/$file" -o "$file"
        fi
    done < manifest
    sha256sum --check --status manifest || { echo 'zlib digest mismatch' >&2; exit 1; }
)

cat > probe.c <<'C'
#include "zlib/adler32.c"
unsigned long probe(const unsigned char *p, unsigned long n) {
    return adler32_z(1, p, n);
}
C
cat > driver.c <<'C'
#include <stdio.h>
unsigned long probe(const unsigned char *, unsigned long);
int main(void) {
    unsigned char buf[11105];
    for (int i=0; i<11105; ++i) buf[i]=(unsigned char)(i*29+5);
    int lengths[]={0,1,2,15,16,17,5551,5552,5553,11104,11105};
    for (unsigned i=0; i<sizeof(lengths)/sizeof(lengths[0]); ++i)
        printf("%lu\n", probe(buf,lengths[i]));
}
C
clang -O2 -fuse-ld=mold probe.c driver.c -o native
./native > expected

cat > check.rs <<'RS'
#![forbid(unsafe_code)]
type Entry = fn(&str, &mut [u8], &[u64], u64) -> Result<u64, String>;

fn checksum(input: &[u8]) -> u64 {
    let mut low = 1;
    let mut high = 0;
    for &byte in input {
        low = (low + u64::from(byte)) % 65521;
        high = (high + low) % 65521;
    }
    (high << 16) | low
}

fn main() {
    let lengths = [0,1,2,15,16,17,5551,5552,5553,11104,11105];
    let input: Vec<u8> = (0..11105).map(|i| (i*29+5) as u8).collect();
    let expected: Vec<u64> = include_str!("expected").lines()
        .map(|v| v.parse().unwrap()).collect();
    assert_eq!(expected.len(), lengths.len());
    for &(label, entry) in CHECKS {
        for (&n, &native) in lengths.iter().zip(&expected) {
            let mut bytes = input.clone();
            let actual = entry("probe", &mut bytes, &[n as u64], 50_000_000).unwrap();
            assert_eq!(native, checksum(&input[..n]), "native length {n}");
            assert_eq!(actual, native, "{label} length {n}");
            assert!(bytes == input, "{label} mutated buffer at length {n}");
        }
        println!("zlib Adler-32 {label} passed {} cases", lengths.len());
    }
}
RS
for index in "${!levels[@]}"; do
    level=${levels[$index]}
    echo "Checking zlib -O$level"
    clang "-O$level" -S -emit-llvm probe.c -o probe.ll
    for mode in default optimized; do
        flags=()
        if [[ $mode == optimized ]]; then flags+=(--opt); fi
        id="case_${index}_$mode"
        "$remelt" emit probe.ll "${flags[@]}" -o "$id.rs"
        declare_compat_module "$id" >> check.rs
        printf '("-O%s %s", %s::run_with_buffer),\n' "$level" "$mode" "$id" >> entries
    done
done
echo 'const CHECKS: &[(&str, Entry)] = &[' >> check.rs
cat entries >> check.rs
echo '];' >> check.rs
rustc --edition=2024 -Dwarnings -C link-arg=-fuse-ld=mold check.rs -o check
./check
