#!/usr/bin/env bash
# Compare the four streaming APIs with native C at each chunk boundary.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${CLANG:=clang}"
case ${1:-} in --interpret|--whole|--opt) ;; *) echo 'Use --interpret, --whole or --opt' >&2; exit 2;; esac
source scripts/xxhash-source.sh

cat > oracle.c <<'C'
#define XXH_STATIC_LINKING_ONLY
#include "xxhash.h"
#include <stdio.h>

#define COUNT(a) (sizeof(a) / sizeof((a)[0]))
#define CHECK(call) do { if ((call) != XXH_OK) return 1; } while (0)
int main(void) {
    unsigned char bytes[4161];
    for (unsigned i = 0; i < sizeof bytes; ++i)
        bytes[i] = (unsigned char)((i * 37 + i / 7) ^ (i >> 2));
    XXH32_state_t a = {0};
    XXH64_state_t b = {0};
    XXH3_state_t c = {0}, d = {0};
    printf("%zu %zu %zu %zu\n", sizeof a, sizeof b, sizeof c, sizeof d);
    const unsigned dense[] = {
        0, 1, 3, 4, 7, 8, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127,
        128, 129, 239, 240, 241, 255, 256, 256, 257, 511, 512, 513,
        1023, 1024, 1025, 2048, 4095, 4096, 4097, 4161
    };
    const unsigned sparse[] = {0, 241, 1024, 1091, 1091, 2048, 4159, 4161};
    const XXH64_hash_t seeds[] = {1, 0x9e3779b185ebca8dULL, 0xffffffffffffffffULL};
    for (unsigned s = 0; s < COUNT(seeds); ++s) {
        XXH64_hash_t seed = seeds[s];
        for (unsigned j = 0; j < 2; ++j) {
            CHECK(XXH32_reset(&a, (XXH32_hash_t)seed));
            CHECK(XXH64_reset(&b, seed));
            CHECK(XXH3_64bits_reset_withSeed(&c, seed));
            CHECK(XXH3_128bits_reset_withSeed(&d, seed));
            unsigned start = 0;
            for (unsigned k = 0; k < (j ? COUNT(sparse) : COUNT(dense)); ++k) {
                unsigned end = j ? sparse[k] : dense[k];
                CHECK(XXH32_update(&a, bytes + start, end - start));
                CHECK(XXH64_update(&b, bytes + start, end - start));
                CHECK(XXH3_64bits_update(&c, bytes + start, end - start));
                CHECK(XXH3_128bits_update(&d, bytes + start, end - start));
                XXH32_hash_t x = XXH32_digest(&a);
                XXH64_hash_t y = XXH64_digest(&b), z = XXH3_64bits_digest(&c);
                XXH128_hash_t h = XXH3_128bits_digest(&d);
                XXH128_hash_t ref = XXH3_128bits_withSeed(bytes, end, seed);
                if (x != XXH32(bytes, end, (XXH32_hash_t)seed) ||
                    y != XXH64(bytes, end, seed) ||
                    z != XXH3_64bits_withSeed(bytes, end, seed) ||
                    h.low64 != ref.low64 || h.high64 != ref.high64) return 2;
                printf("%d %llu %u %u %u %llu %llu %llu %llu\n", k == 0,
                    (unsigned long long)seed, start, end, x, (unsigned long long)y,
                    (unsigned long long)z, (unsigned long long)h.low64,
                    (unsigned long long)h.high64);
                start = end;
            }
        }
    }
    return ferror(stdout);
}
C
run_xxhash "$1" <<'RS'
fn compare(run: impl Fn(&str, &mut [u8], &[RegionArg], u64) -> Result<u64, String>) {
    use RegionArg::{Offset, Scalar};
    let reference = std::fs::read_to_string("answers").unwrap();
    let rows: Vec<Vec<u64>> = reference.lines().map(|line| {
        line.split_ascii_whitespace().map(|x| x.parse().unwrap()).collect()
    }).collect();
    assert_eq!(rows.len(), 133);
    assert_eq!(rows[0].len(), 4);
    let input: Vec<_> = (0..4161).map(|i| ((i * 37 + i / 7) ^ (i >> 2)) as u8).collect();
    for (id, name) in ["XXH32", "XXH64", "XXH3_64bits", "XXH3_128bits"].iter().enumerate() {
        let reset = format!("{name}_reset{}", if id >= 2 { "_withSeed" } else { "" });
        let update = format!("{name}_update");
        let digest = format!("{name}_digest");
        // Nonzero XXH3 seeds select the in-state secret. No pointer to
        // storage from an earlier guest invocation is needed.
        let size = rows[0][id] as usize;
        let mut memory = vec![0; size];
        memory.extend([0xcc; 32]);
        memory.extend_from_slice(&input);
        let output = size + 8;
        let mut resets = 0;
        let mut previous = 0;
        for row in &rows[1..] {
            assert_eq!(row.len(), 9);
            let (seed, start, end) = (row[1], row[2], row[3]);
            assert_ne!(seed, 0);
            if row[0] == 1 {
                if resets > 0 { assert_eq!(previous, 4161); }
                assert_eq!(run(&reset, &mut memory, &[Offset(0), Scalar(seed)], 1_000_000),
                    Ok(0), "{reset} seed {seed}");
                resets += 1;
                previous = 0;
            }
            assert_eq!(start, previous);
            assert!(start <= end && end <= 4161);
            let args = [Offset(0), Offset((size + 32) as u64 + start), Scalar(end - start)];
            assert_eq!(run(&update, &mut memory, &args, 1_000_000), Ok(0),
                "{update} seed {seed} interval {start}..{end}");
            assert_eq!(memory[size..size+32], [0xcc; 32]);
            assert_eq!(memory[size+32..], input);
            let before = memory.clone();
            if id == 3 {
                let args = [Offset(output as u64), Offset(0)];
                assert_eq!(run(&digest, &mut memory, &args, 1_000_000), Ok(0));
                assert_eq!(memory[output..output+8], row[7].to_le_bytes(), "low at {end}");
                assert_eq!(memory[output+8..output+16], row[8].to_le_bytes(), "high at {end}");
                memory[output..output+16].fill(0xcc);
            } else {
                assert_eq!(run(&digest, &mut memory, &[Offset(0)], 1_000_000),
                    Ok(row[4+id]), "{digest} seed {seed} prefix {end}");
            }
            assert!(memory == before, "{digest} modified state, guards or input");
            previous = end;
        }
        assert_eq!((resets, previous), (6, 4161));
        println!("{name}: 6 resets, 132 updates and 132 digests matched native C");
    }
}
RS
