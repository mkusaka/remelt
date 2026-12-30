#!/usr/bin/env bash
# Compare uncompress2 status, byte counts and the complete staged region.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/zlib-source.sh
: "${CLANG:=clang}"
: "${LLVM_LINK:=llvm-link}"
case ${1:-} in --interpret|--whole|--opt) ;; *) echo 'Use --interpret, --whole or --opt' >&2; exit 2;; esac
: "${ZLIB_OPT:=2}"
case $ZLIB_OPT in 0|1|2|3|s|z) ;; *) echo 'Invalid ZLIB_OPT' >&2; exit 2;; esac
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
extract_zlib_source
cd zlib-1.3.1
# Link the streaming driver as a separate eighth translation unit.
cat > stream.c <<'C'
#include "zlib.h"
#include <string.h>

/* The first 16 bytes receive input and output counts. The source,
   optional dictionary and destination have separate guard bands. */
int stream_probe(unsigned char *p, unsigned n, unsigned d, unsigned cap,
                 unsigned in_step, unsigned out_step) {
    z_stream s = {0};
    int rc = inflateInit(&s);
    if (rc != Z_OK) return rc;
    s.next_in = p + 16;
    s.next_out = p + 48 + n + d;
    unsigned supplied = 0, space = 0;
    for (;;) {
        if (!s.avail_in && supplied < n) {
            s.avail_in = n - supplied < in_step ? n - supplied : in_step;
            supplied += s.avail_in;
        }
        if (!s.avail_out && space < cap) {
            s.avail_out = cap - space < out_step ? cap - space : out_step;
            space += s.avail_out;
        }
        rc = inflate(&s, Z_NO_FLUSH);
        if (rc == Z_NEED_DICT && d) {
            rc = inflateSetDictionary(&s, p + 32 + n, d);
        }
        if (rc != Z_OK) break;
    }
    memcpy(p, &s.total_in, 8);
    memcpy(p + 8, &s.total_out, 8);
    int end = inflateEnd(&s);
    return end == Z_OK ? rc : end;
}
C
units=(inflate inffast inftrees uncompr zutil adler32 crc32 stream)
for src in "${units[@]}"; do
    "$CLANG" "-O$ZLIB_OPT" -emit-llvm -c "$src.c" -o "$src.bc"
done
"$LLVM_LINK" -S "${units[@]/%/.bc}" -o linked.ll
"$remelt" check linked.ll

# Generate valid streams independently of the translated decoder. Exercise
# trailing bytes, truncation, a bad Adler-32 and insufficient destination space.
python3 - <<'PY'
import re
import struct
import zlib
from pathlib import Path

# The two fixed Huffman tables use the code layout uint8, uint8, uint16.
# Decode the pinned header independently of the LLVM global initializer.
header = Path("inffixed.h").read_text()
for name, count in [("lenfix", 512), ("distfix", 32)]:
    body = header.split(f"static const code {name}[{count}] = {{", 1)[1].split("};", 1)[0]
    rows = re.findall(r"\{(\d+),(\d+),(\d+)\}", body)
    if len(rows) != count:
        raise SystemExit(f"unexpected {name} table length")
    Path(name + ".bin").write_bytes(b"".join(struct.pack("<BBH", *map(int, row)) for row in rows))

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

# Each step pair stresses a different refill boundary. Record the expected
# status and plaintext independently of the native oracle's counters.
dictionary = bytes(range(251)) * 3 + b"preset-text"
raw = dictionary[-223:] * 6 + b"terminal"
c = zlib.compressobj(6, zdict=dictionary)
stream = c.compress(raw) + c.flush()
with open("stream.inputs", "wb") as out:
    def send(src, preset, capacity, in_step, out_step, status, plain):
        out.write(struct.pack("<5IiI", len(src), len(preset), capacity, in_step, out_step,
                              status, len(plain)))
        out.write(src + preset + plain)

    for step_in, step_out in [(1, 7), (11, 1), (512, 512)]:
        send(stream + b"suffix", dictionary, len(raw) + 7, step_in, step_out, 1, raw)
        send(stream, b"", len(raw), step_in, step_out, 2, b"")
        send(stream, dictionary[:-1] + b"x", len(raw), step_in, step_out, -3, b"")
        send(stream[:-1], dictionary, len(raw) + 1, step_in, step_out, -5, raw)
        send(stream, dictionary, 11, step_in, step_out, -5, raw[:11])
        send(zlib.compress(raw), b"", len(raw) + 1, step_in, step_out, 1, raw)
PY
cat > oracle.c <<'C'
#include "zlib.h"
#include <stdint.h>
#include <stdio.h>
#include <string.h>
_Static_assert(sizeof(unsigned long) == 8, "requires LP64");
int stream_probe(unsigned char *, unsigned, unsigned, unsigned, unsigned, unsigned);
static int streaming(void) {
    unsigned char region[16384], expected[4096];
    uint32_t fields[7];
    while (fread(fields, sizeof(fields), 1, stdin)) {
        unsigned n = fields[0], d = fields[1], cap = fields[2], len = fields[6];
        if (n > 4096 || d > 4096 || cap > 4096 || len > cap) return 1;
        unsigned size = 64 + n + d + cap;
        memset(region, 0xa5, size);
        if (fread(region + 16, 1, n, stdin) != n ||
            fread(region + 32 + n, 1, d, stdin) != d ||
            fread(expected, 1, len, stdin) != len) return 2;
        uint32_t rc = stream_probe(region, n, d, cap, fields[3], fields[4]);
        uint64_t produced;
        memcpy(&produced, region + 8, 8);
        if (rc != fields[5] || produced != len ||
            memcmp(region + 48 + n + d, expected, len)) return 3;
        fwrite(region, 1, size, stdout);
    }
    return ferror(stdin) || ferror(stdout);
}
int main(int argc, char **argv) {
    if (argc == 2 && !strcmp(argv[1], "streams")) return streaming();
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
"$CLANG" "-O$ZLIB_OPT" -fuse-ld=mold oracle.c "${units[@]/%/.c}" -o native
./native < inputs > answers
./native streams < stream.inputs > stream.answers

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
        check_tables(&m.globals);
        compare(|name, data, args, fuel| remelt::interpreter::run_with_region(&m, name, data, args, fuel));
    }
}
RS
else
    if [[ $1 == --opt ]]; then args=(--opt); fi
    "$remelt" emit linked.ll "${args[@]}" -o probe.rs
    cat >>probe.rs <<'RS'
fn main() {
    let mut machine = Machine::new(50_000_000);
    install(&mut machine).unwrap();
    check_tables(&machine.globals);
    compare(run_with_region);
}
RS
    args=()
fi
cat >>probe.rs <<'RS'
fn check_tables<T: AsRef<[u8]>>(globals: &[T]) {
    let lenfix: &[u8; 2048] = include_bytes!("lenfix.bin");
    let distfix: &[u8; 128] = include_bytes!("distfix.bin");
    for (name, expected) in [("lenfix", lenfix.as_slice()), ("distfix", distfix.as_slice())] {
        let found = globals.iter().map(|g| g.as_ref()).filter(|data| *data == expected).count();
        assert_eq!(found, 1, "expected one exact copy of {name}");
    }
    println!("544 fixed Huffman entries matched");
}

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
    compare_streams(run);
}

fn compare_streams(run: impl Fn(&str, &mut [u8], &[RegionArg], u64) -> Result<u64, String>) {
    use RegionArg::{Offset, Scalar};
    let mut input = include_bytes!("stream.inputs").as_slice();
    let mut answers = include_bytes!("stream.answers").as_slice();
    for record in 0..18 {
        let fields: [usize; 7] = std::array::from_fn(|i| {
            u32::from_le_bytes(input[4 * i..4 * i + 4].try_into().unwrap()) as usize
        });
        let [n, d, cap, step_in, step_out, status, len] = fields;
        input = &input[28..];
        let mut data = vec![0xa5; 64 + n + d + cap];
        data[16..16 + n].copy_from_slice(&input[..n]);
        data[32 + n..32 + n + d].copy_from_slice(&input[n..n + d]);
        let plain = &input[n + d..n + d + len];
        input = &input[n + d + len..];
        let args = [Offset(0), Scalar(n as u64), Scalar(d as u64), Scalar(cap as u64),
                    Scalar(step_in as u64), Scalar(step_out as u64)];
        let result = run("stream_probe", &mut data, &args, 50_000_000);
        assert_eq!(result, Ok(status as u64), "stream record {record}");
        let (expected, rest) = answers.split_at(data.len());
        if let Some(i) = data.iter().zip(expected).position(|(a, b)| a != b) {
            panic!("stream record {record}, byte {i}: got {}, expected {}", data[i], expected[i]);
        }
        assert_eq!(&data[48 + n + d..48 + n + d + len], plain, "stream record {record}");
        answers = rest;
    }
    assert!(input.is_empty() && answers.is_empty());
    println!("18 streaming and dictionary records matched");
}
RS
rustc --edition=2024 -Dwarnings -C link-arg=-fuse-ld=mold "${args[@]}" probe.rs -o probe
./probe
