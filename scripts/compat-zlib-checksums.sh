#!/usr/bin/env bash
# Compare strict CRC-32 and Adler-32 entry points from the complete round-trip module.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${CLANG:=clang}"
: "${LLVM_LINK:=llvm-link}"
case ${1:-} in --interpret|--whole|--opt) ;; *) echo 'Use --interpret, --whole or --opt' >&2; exit 2;; esac
: "${ZLIB_OPT:=2}"
case $ZLIB_OPT in 0|1|2|3|s|z) ;; *) echo 'Invalid ZLIB_OPT' >&2; exit 2;; esac
source scripts/zlib-source.sh
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
extract_zlib_source
cd zlib-1.3.1
units=(compress uncompr deflate trees inflate inftrees inffast adler32 crc32 zutil)
for src in "${units[@]}"; do
    "$CLANG" "-O$ZLIB_OPT" -emit-llvm -c "$src.c" -o "$src.bc"
done
"$LLVM_LINK" -S "${units[@]/%/.bc}" -o linked.ll
"$remelt" check linked.ll
cat > oracle.c <<'C'
#define _LARGEFILE64_SOURCE
#include "zlib.h"
#include <stdio.h>
#include <stdlib.h>
_Static_assert(sizeof(z_off_t) == 8 && sizeof(uLong) == 8, "requires LP64");

/* left and right are CRC-32, Adler-32 pairs. */
static void combine(uLong lc, uLong la, uLong rc, uLong ra, z_off_t n, uLong c, uLong a) {
    uLong op = crc32_combine_gen(n);
    if (op != crc32_combine_gen64(n) || crc32_combine_op(lc, rc, op) != c ||
        crc32_combine(lc, rc, n) != c || crc32_combine64(lc, rc, n) != c ||
        adler32_combine(la, ra, n) != a || adler32_combine64(la, ra, n) != a) exit(1);
    printf("%lu %lu %lu %lu %lu %lu %lu %lu\n", lc, la, rc, ra, (uLong)n, op, c, a);
}

int main(void) {
    _Alignas(8) unsigned char data[11120];
    const unsigned lengths[] = {0,1,2,7,8,9,15,16,17,39,40,41,46,47,48,79,80,81,
                                256,257,5551,5552,5553,11105};
    for (unsigned i = 0; i < sizeof data; ++i) data[i] = i * 29 + (i >> 6) + 7;
    if (crc32_z(123, NULL, 0) != 0 || adler32_z(123, NULL, 0) != 1) return 2;
    for (unsigned i = 0; i < 40; ++i) {
        unsigned off = i % 8;
        unsigned n = i < 24 ? lengths[i] : (i < 32 ? 47 : 87);
        unsigned split = i >= 24 ? off + 1 : i % 3 == 0 ? 0 : i % 3 == 1 ? n : n / 2;
        const unsigned char *p = data + off;
        uLong c = crc32_z(0, p, n), a = adler32_z(1, p, n);
        uLong lc = crc32_z(0, p, split), la = adler32_z(1, p, split);
        if (crc32(0, p, n) != c || adler32(1, p, n) != a ||
            crc32_z(lc, p + split, n - split) != c ||
            adler32_z(la, p + split, n - split) != a) return 3;
        printf("%u %u ", off, split);
        combine(lc, la, crc32_z(0, p + split, n - split),
                adler32_z(1, p + split, n - split), n - split, c, a);
    }
    /* Double a logical block of zeros without allocating it. */
    unsigned char zero = 0;
    uLong c = crc32_z(0, &zero, 1), a = adler32_z(1, &zero, 1);
    for (z_off_t n = 1; n <= ((z_off_t)1 << 40); n *= 2) {
        uLong cc = crc32_combine(c, c, n), aa = adler32_combine(a, a, n);
        combine(c, a, c, a, n, cc, aa);
        c = cc;
        a = aa;
    }
    return ferror(stdout);
}
C
"$CLANG" "-O$ZLIB_OPT" -fuse-ld=mold oracle.c "${units[@]/%/.c}" -o native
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
    let check = |name: &str, data: &mut [u8], args: &[RegionArg], expected: u64| {
        let result = run(name, data, args, 50_000_000);
        assert_eq!(result, Ok(expected), "{name} {args:?}");
    };
    for (name, initial) in [("crc32_z", 0), ("adler32_z", 1)] {
        check(name, &mut [], &[Scalar(123), Null, Scalar(0)], initial);
    }
    let mut answers = include_str!("answers").lines();
    for i in 0..81 {
        let row: Vec<u64> = answers.next().unwrap().split_ascii_whitespace()
            .map(|s| s.parse().unwrap()).collect();
        let (placement, fields) = row.split_at(if i < 40 { 2 } else { 0 });
        let &[lc, la, rc, ra, n, op, c, a] = fields else { panic!("bad checksum record") };
        if let &[off, split] = placement {
            let total = n + split;
            let original: Vec<_> = (0..off + total + 8).map(|j| (j * 29 + (j >> 6) + 7) as u8).collect();
            let mut data = original.clone();
            for (name, alias, seed, left, right, whole) in [
                ("crc32_z", "crc32", 0, lc, rc, c),
                ("adler32_z", "adler32", 1, la, ra, a),
            ] {
                for entry in [name, alias] {
                    check(entry, &mut data, &[Scalar(seed), Offset(off), Scalar(total)], whole);
                }
                check(name, &mut data, &[Scalar(seed), Offset(off), Scalar(split)], left);
                check(name, &mut data, &[Scalar(seed), Offset(off + split), Scalar(n)], right);
                check(name, &mut data, &[Scalar(left), Offset(off + split), Scalar(n)], whole);
            }
            assert!(data == original, "input changed in checksum record {i}");
        } else {
            assert_eq!(n, 1u64 << (i - 40));
        }
        for name in ["crc32_combine_gen", "crc32_combine_gen64"] {
            check(name, &mut [], &[Scalar(n)], op);
        }
        check("crc32_combine_op", &mut [], &[Scalar(lc), Scalar(rc), Scalar(op)], c);
        for name in ["crc32_combine", "crc32_combine64"] {
            check(name, &mut [], &[Scalar(lc), Scalar(rc), Scalar(n)], c);
        }
        for name in ["adler32_combine", "adler32_combine64"] {
            check(name, &mut [], &[Scalar(la), Scalar(ra), Scalar(n)], a);
        }
    }
    assert!(answers.next().is_none());
    println!("40 checksum inputs and 81 combinations matched");
}
RS
rustc --edition=2024 -Dwarnings -C codegen-units=1 -C link-arg=-fuse-ld=mold "${args[@]}" probe.rs -o probe
./probe
