#!/usr/bin/env bash
# Verify every upstream one-shot vector for XXH32, XXH64 and seeded XXH3 against native C and Remelt.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${CLANG:=clang}"
case ${1:-} in --interpret|--whole|--opt) ;; *) echo 'Use --interpret, --whole or --opt' >&2; exit 2;; esac
source scripts/xxhash-source.sh

cat > oracle.c <<'C'
#include "cli/xsum_config.h"
#include "xxhash.h"
#include "tests/sanity_test_vectors.h"
#include <stdio.h>
#define COUNT(a) (sizeof(a) / sizeof((a)[0]))
_Static_assert(COUNT(XSUM_XXH32_testdata) == 8322, "XXH32 vector count");
_Static_assert(COUNT(XSUM_XXH64_testdata) == 8322, "XXH64 vector count");
_Static_assert(COUNT(XSUM_XXH3_testdata) == 8322, "XXH3 vector count");
_Static_assert(COUNT(XSUM_XXH128_testdata) == 12483, "XXH128 vector count");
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
    for (unsigned i=0; i<COUNT(XSUM_XXH3_testdata); ++i) {
        XSUM_testdata64_t a=XSUM_XXH3_testdata[i];
        if (a.len!=i/2) return 3;
        XXH64_hash_t h=XXH3_64bits_withSeed(a.len?bytes:NULL,a.len,a.seed);
        if (h!=a.Nresult) return 4;
        printf("%u %llu %llu\n", a.len, (unsigned long long)a.seed, (unsigned long long)h);
    }
    for (unsigned i=0; i<COUNT(XSUM_XXH128_testdata); ++i) {
        XSUM_testdata128_t a=XSUM_XXH128_testdata[i];
        if (a.len!=i/3) return 5;
        XXH128_hash_t h=XXH3_128bits_withSeed(a.len?bytes:NULL,a.len,a.seed);
        if (h.low64!=a.Nresult.low64 || h.high64!=a.Nresult.high64) return 6;
        printf("%u %llu %llu %llu\n", a.len, (unsigned long long)a.seed,
               (unsigned long long)h.low64, (unsigned long long)h.high64);
    }
    const XXH128_hash_t values[] = {
        {0, 0}, {1, 0}, {0xffffffff, 0}, {0x100000000ULL, 0},
        {0x7fffffffffffffffULL, 0}, {0x8000000000000000ULL, 0},
        {~0ULL, 0}, {0, 1}, {0, 0x7fffffffffffffffULL},
        {0, 0x8000000000000000ULL}, {~0ULL, ~0ULL},
        {0x0123456789abcdefULL, 0xfedcba9876543210ULL}
    };
    for (unsigned i = 0; i < COUNT(values); ++i) {
        XXH128_hash_t x = values[i];
        XXH32_canonical_t c32;
        XXH64_canonical_t c64;
        XXH128_canonical_t c128;
        XXH32_canonicalFromHash(&c32, (XXH32_hash_t)x.low64);
        XXH64_canonicalFromHash(&c64, x.low64);
        XXH128_canonicalFromHash(&c128, x);
        XXH128_hash_t decoded = XXH128_hashFromCanonical(&c128);
        if (XXH32_hashFromCanonical(&c32) != (XXH32_hash_t)x.low64 ||
            XXH64_hashFromCanonical(&c64) != x.low64 ||
            decoded.low64 != x.low64 || decoded.high64 != x.high64) return 7;
        printf("%llu %llu", (unsigned long long)x.low64, (unsigned long long)x.high64);
        for (unsigned k = 0; k < sizeof c32.digest; ++k) printf(" %u", (unsigned)c32.digest[k]);
        for (unsigned k = 0; k < sizeof c64.digest; ++k) printf(" %u", (unsigned)c64.digest[k]);
        for (unsigned k = 0; k < sizeof c128.digest; ++k) printf(" %u", (unsigned)c128.digest[k]);
        putchar('\n');
    }
    for (unsigned i = 0; i < COUNT(values); ++i)
        for (unsigned j = 0; j < COUNT(values); ++j)
            printf("%u %u\n", (unsigned)XXH128_cmp(&values[i], &values[j]),
                   (unsigned)XXH128_isEqual(values[i], values[j]));
    return ferror(stdout);
}
C
run_xxhash "$1" <<'RS'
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
    for index in 0..8322 {
        let mut row = answers.next().unwrap().split_ascii_whitespace();
        let [len,seed,expected] = std::array::from_fn(|_| row.next().unwrap().parse::<u64>().unwrap());
        assert!(row.next().is_none());
        assert_eq!(len,index/2);
        let mut data=original[..len as usize].to_vec();
        let ptr=if len==0 {Null} else {Offset(0)};
        let actual=run("XXH3_64bits_withSeed",&mut data,&[ptr,Scalar(len),Scalar(seed)],1_000_000);
        assert_eq!(actual,Ok(expected),"XXH3-64 index {index}");
        assert!(data==original[..len as usize]);
    }
    for index in 0..12483 {
        let mut row=answers.next().unwrap().split_ascii_whitespace();
        let [len,seed,lo,hi] = std::array::from_fn(|_| row.next().unwrap().parse::<u64>().unwrap());
        assert!(row.next().is_none());
        assert_eq!(len,index/3);
        let mut data=vec![0xcc;24];
        data.extend_from_slice(&original[..len as usize]);
        let ptr=if len==0 {Null} else {Offset(24)};
        let actual=run("XXH3_128bits_withSeed",&mut data,&[Offset(0),ptr,Scalar(len),Scalar(seed)],1_000_000);
        assert_eq!(actual,Ok(0),"XXH3-128 index {index}");
        assert_eq!(data[..8],lo.to_le_bytes(),"low word {index}");
        assert_eq!(data[8..16],hi.to_le_bytes(),"high word {index}");
        assert_eq!(data[16..24],[0xcc;8]);
        assert!(data[24..]==original[..len as usize]);
    }
    let mut values = Vec::new();
    for _ in 0..12 {
        let mut row = answers.next().unwrap().split_ascii_whitespace();
        let [lo, hi] = std::array::from_fn(|_| row.next().unwrap().parse::<u64>().unwrap());
        values.push((lo, hi));
        let mut expected = [0xcc; 64];
        let mut data = expected;
        // Compare bytes before decoding, so matching inverse bugs cannot cancel.
        for (name, offset, width) in [("XXH32", 0, 4), ("XXH64", 8, 8), ("XXH128", 16, 16)] {
            for byte in &mut expected[offset..offset+width] {
                *byte = row.next().unwrap().parse().unwrap();
            }
            let args = [Offset(offset as u64), Scalar(lo), Scalar(hi)];
            let n = if width == 16 { 3 } else { 2 };
            assert_eq!(run(&format!("{name}_canonicalFromHash"), &mut data, &args[..n], 500), Ok(0));
            assert_eq!(data, expected, "{name} canonical bytes and guards");
        }
        assert!(row.next().is_none());
        assert_eq!(run("XXH32_hashFromCanonical", &mut data, &[Offset(0)], 500), Ok(lo as u32 as u64));
        assert_eq!(run("XXH64_hashFromCanonical", &mut data, &[Offset(8)], 500), Ok(lo));
        assert_eq!(run("XXH128_hashFromCanonical", &mut data, &[Offset(40), Offset(16)], 500), Ok(0));
        expected[40..48].copy_from_slice(&lo.to_le_bytes());
        expected[48..56].copy_from_slice(&hi.to_le_bytes());
        assert_eq!(data, expected, "decoded words and guards");
    }
    for &(a, b) in &values {
        for &(x, y) in &values {
            let mut row = answers.next().unwrap().split_ascii_whitespace();
            let [cmp, equal] = std::array::from_fn(|_| row.next().unwrap().parse::<u64>().unwrap());
            assert!(row.next().is_none());
            let mut data = [0; 32];
            for (slot, word) in data.as_chunks_mut::<8>().0.iter_mut().zip([a,b,x,y]) {
                *slot = word.to_le_bytes();
            }
            let original = data;
            assert_eq!(run("XXH128_cmp", &mut data, &[Offset(0), Offset(16)], 500), Ok(cmp));
            assert_eq!(data, original);
            assert_eq!(run("XXH128_isEqual", &mut data, &[a,b,x,y].map(Scalar), 500), Ok(equal));
        }
    }
    println!("72 canonical conversions and 288 comparisons matched native C");
    assert!(answers.next().is_none());
    println!("8322 XXH32, 8322 XXH64, 8322 XXH3-64 and 12483 XXH3-128 vectors matched");
}
RS
