#!/usr/bin/env bash
# Verify every upstream XXH32 and XXH64 one-shot vector against native C and Remelt.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${CLANG:=clang}"
case ${1:-} in --interpret|--whole|--opt) ;; *) echo 'Use --interpret, --whole or --opt' >&2; exit 2;; esac
if [[ -n ${XXHASH_ARCHIVE:-} ]]; then XXHASH_ARCHIVE=$(realpath "$XXHASH_ARCHIVE"); fi
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
if [[ -n ${XXHASH_ARCHIVE:-} ]]; then
    cp "$XXHASH_ARCHIVE" source.tar.gz
else
    curl -fsSL --retry 2 --max-time 60 \
        https://codeload.github.com/Cyan4973/xxHash/tar.gz/refs/tags/v0.8.3 -o source.tar.gz
fi
echo 'aae608dfe8213dfd05d909a57718ef82f30722c392344583d3f39050c7f29a80  source.tar.gz' | sha256sum -c --status
tar -xzf source.tar.gz
cd xxHash-0.8.3
"$CLANG" -O2 -DXXH_NO_XXH3 -S -emit-llvm xxhash.c -o linked.ll
"$remelt" check linked.ll
"$CLANG" -O2 -DXXH_NO_XXH3 -c xxhash.c -o native.o

# The vector header also declares 128-bit records, so keep their type
# declarations visible only in this separate native driver.
cat > oracle.c <<'C'
#include "cli/xsum_config.h"
#include "xxhash.h"
#include "tests/sanity_test_vectors.h"
#include <stdio.h>
#define COUNT(a) (sizeof(a) / sizeof((a)[0]))
_Static_assert(COUNT(XSUM_XXH32_testdata) == 8322, "XXH32 vector count");
_Static_assert(COUNT(XSUM_XXH64_testdata) == 8322, "XXH64 vector count");
int main(void) {
    unsigned char bytes[4161];
    XSUM_U64 state = 2654435761U;
    for (unsigned i = 0; i < sizeof bytes; ++i) {
        bytes[i] = (unsigned char)(state >> 56);
        state *= 11400714785074694797ULL;
    }
    for (unsigned i = 0; i < COUNT(XSUM_XXH32_testdata); ++i) {
        XSUM_testdata32_t a = XSUM_XXH32_testdata[i];
        XSUM_testdata64_t b = XSUM_XXH64_testdata[i];
        if (a.len != i / 2 || a.len != b.len) return 1;
        const void *p = a.len ? bytes : NULL;
        XXH32_hash_t h32 = XXH32(p, a.len, a.seed);
        XXH64_hash_t h64 = XXH64(p, b.len, b.seed);
        if (h32 != a.Nresult || h64 != b.Nresult) {
            fprintf(stderr, "native mismatch at upstream index %u\n", i);
            return 2;
        }
        printf("%u %u %u %llu %llu\n", a.len, a.seed, h32,
               (unsigned long long)b.seed, (unsigned long long)h64);
    }
    return ferror(stdout);
}
C
"$CLANG" -O2 -fuse-ld=mold oracle.c native.o -o native
./native > answers
args=()
if [[ $1 == --interpret ]]; then
    args=(--extern "remelt=$library")
    cat > probe.rs <<'RS'
#![forbid(unsafe_code)]
use remelt::interpreter::RegionArg;
fn main() {
    let mut m = remelt::parser::parse(&std::fs::read_to_string("linked.ll").unwrap()).unwrap();
    for optimized in [false, true] {
        if optimized {
            remelt::opt::promote(&mut m);
            remelt::opt::narrow_unsigned(&mut m);
            remelt::opt::fold(&mut m);
        }
        compare(|name, data, args, fuel| remelt::interpreter::run_with_region(&m, name, data, args, fuel));
    }
}
RS
else
    if [[ $1 == --opt ]]; then args=(--opt); fi
    "$remelt" emit linked.ll "${args[@]}" -o probe.rs
    echo 'fn main() { compare(run_with_region); }' >> probe.rs
    args=()
fi
cat >>probe.rs <<'RS'
fn compare(run: impl Fn(&str, &mut [u8], &[RegionArg], u64) -> Result<u64, String>) {
    use RegionArg::{Null, Offset, Scalar};
    // Reconstruct tests/sanity_test.c's input independently in Rust.
    let mut state = 2_654_435_761u64;
    let mut original = [0u8; 4161];
    for byte in &mut original {
        *byte = (state >> 56) as u8;
        state = state.wrapping_mul(11_400_714_785_074_694_797);
    }
    let text = std::fs::read_to_string("answers").unwrap();
    let mut answers = text.lines();
    for index in 0..8322 {
        let mut row = answers.next().unwrap().split_ascii_whitespace();
        let [len, seed32, h32, seed64, h64] =
            std::array::from_fn(|_| row.next().unwrap().parse::<u64>().unwrap());
        assert!(row.next().is_none());
        assert_eq!(len, index / 2);
        let bytes = &original[..len as usize];
        let mut data = bytes.to_vec();
        for (name, seed, expected) in [("XXH32", seed32, h32), ("XXH64", seed64, h64)] {
            let ptr = if len == 0 { Null } else { Offset(0) };
            let result = run(name, &mut data, &[ptr, Scalar(len), Scalar(seed)], 1_000_000);
            assert_eq!(result, Ok(expected), "{name} index {index}, length {len}, seed {seed}");
            assert!(data == bytes, "{name} changed the input at index {index}");
        }
    }
    assert!(answers.next().is_none());
    println!("8322 XXH32 and 8322 XXH64 vectors matched");
}
RS
rustc --edition=2024 -Dwarnings -C codegen-units=1 -C link-arg=-fuse-ld=mold "${args[@]}" probe.rs -o probe
./probe
