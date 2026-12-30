#!/usr/bin/env bash
# Compare uncompress2 status, byte counts and the complete staged region.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/zlib-source.sh
: "${CLANG:=clang}"
: "${LLVM_LINK:=llvm-link}"
case ${1:-} in --interpret|--whole|--opt) ;; *) echo 'Use --interpret, --whole or --opt' >&2; exit 2;; esac
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
extract_zlib_source
cd zlib-1.3.1
units=(inflate inffast inftrees uncompr zutil adler32 crc32)
for src in "${units[@]}"; do
    "$CLANG" -O2 -emit-llvm -c "$src.c" -o "$src.bc"
done
"$LLVM_LINK" -S "${units[@]/%/.bc}" -o linked.ll
"$remelt" check linked.ll

# Generate valid streams independently of the translated decoder. Exercise
# trailing bytes, truncation, a bad Adler-32 and insufficient destination space.
python3 - <<'PY'
import struct
import zlib

kinds = set()
with open("inputs", "wb") as out:
    def record(stream, capacity):
        out.write(struct.pack("<QQ", capacity, len(stream)) + stream)

    for raw in [b"", b"a", b"abc" * 22,
                bytes(range(256)) * 3 + b"A" * 900 + b"12342646x" * 90,
                bytes((i * i * 17 + (i // 5) ** 2) % 227 for i in range(11000))]:
        for level, strategy in [(0, zlib.Z_DEFAULT_STRATEGY), (6, zlib.Z_FIXED),
                                (9, zlib.Z_DEFAULT_STRATEGY)]:
            c = zlib.compressobj(level, zlib.DEFLATED, 15, 8, strategy)
            stream = c.compress(raw) + c.flush()
            kinds.add((stream[2] >> 1) & 3)
            record(stream, len(raw))
            record(stream + b"trailing", len(raw) + 16)
            record(stream[:-1], len(raw) + 16)
            record(stream[:-1] + bytes([stream[-1] ^ 1]), len(raw) + 16)
            record(stream, max(len(raw) - 1, 0))
    record(b"", 0)
    record(b"badheader", 1)
    record(b"\x78\x9c\xff", 32)
if kinds != {0, 1, 2}:
    raise SystemExit("expected stored, fixed and dynamic DEFLATE blocks")
PY
cat > oracle.c <<'C'
#include "zlib.h"
#include <stdint.h>
#include <stdio.h>
#include <string.h>
_Static_assert(sizeof(unsigned long) == 8, "requires LP64");
int main(void) {
    unsigned long n, cap;
    unsigned char region[2 * 65536 + 48];
    while (fread(&cap, 8, 1, stdin)) {
        if (!fread(&n, 8, 1, stdin) || n > 65536 || cap > 65536) return 1;
        unsigned long size = cap + n + 48;
        memset(region, 0xa5, size);
        if (fread(region + 16, 1, n, stdin) != n) return 2;
        uint32_t status = uncompress2(region + 32 + n, &cap, region + 16, &n);
        memcpy(region, &cap, 8);
        memcpy(region + 8, &n, 8);
        fwrite(&status, 4, 1, stdout);
        fwrite(region, 1, size, stdout);
    }
    return ferror(stdin) || ferror(stdout);
}
C
"$CLANG" -O2 -fuse-ld=mold oracle.c "${units[@]/%/.c}" -o native
./native < inputs > answers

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
    use RegionArg::Offset;
    let mut input = include_bytes!("inputs").as_slice();
    let mut answers = include_bytes!("answers").as_slice();
    let mut statuses = std::collections::BTreeSet::new();
    for record in 0..78 {
        let cap = u64::from_le_bytes(input[..8].try_into().unwrap()) as usize;
        let n = u64::from_le_bytes(input[8..16].try_into().unwrap()) as usize;
        // Two lengths, compressed bytes, a guard, output and a final guard.
        let mut data = vec![0xa5; 48 + cap + n];
        data[..16 + n].copy_from_slice(&input[..16 + n]);
        input = &input[16 + n..];
        let args = [Offset(32 + n as u64), Offset(0), Offset(16), Offset(8)];
        let status = u32::from_le_bytes(answers[..4].try_into().unwrap());
        statuses.insert(status as i32);
        let result = run("uncompress2", &mut data, &args, 50_000_000);
        assert_eq!(result, Ok(u64::from(status)), "record {record}, n={n}, cap={cap}");
        let (expected, rest) = answers[4..].split_at(data.len());
        if let Some(i) = data.iter().zip(expected).position(|(a, b)| a != b) {
            panic!("record {record}, byte {i}: got {}, expected {}", data[i], expected[i]);
        }
        answers = rest;
    }
    assert!(input.is_empty() && answers.is_empty());
    assert_eq!(statuses, [-5, -3, 0].into_iter().collect());
    println!("78 uncompress2 records matched");
}
RS
rustc --edition=2024 -Dwarnings -C link-arg=-fuse-ld=mold "${args[@]}" probe.rs -o probe
./probe
