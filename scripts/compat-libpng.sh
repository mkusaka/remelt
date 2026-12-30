#!/usr/bin/env bash
# Compare the in-memory libpng signature, integer readers and scanline filters with native C.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/zlib-source.sh
: "${CLANG:=clang}"
: "${LLVM_LINK:=llvm-link}"
: "${OPT:=opt}"
case ${1:-} in --interpret|--whole|--opt) ;; *) echo 'Use --interpret, --whole or --opt' >&2; exit 2;; esac
if [[ -n ${LIBPNG_ARCHIVE:-} ]]; then LIBPNG_ARCHIVE=$(realpath "$LIBPNG_ARCHIVE"); fi
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
extract_zlib_source
if [[ -n ${LIBPNG_ARCHIVE:-} ]]; then
    cp "$LIBPNG_ARCHIVE" source.tar.gz
else
    curl -fsSL --retry 2 --max-time 60 \
        https://codeload.github.com/pnggroup/libpng/tar.gz/refs/tags/v1.6.55 -o source.tar.gz
fi
echo '71a2c5b1218f60c4c6d2f1954c7eb20132156cae90bdb90b566c24db002782a6  source.tar.gz' | sha256sum -c --status
tar -xzf source.tar.gz
cd libpng-1.6.55
cp scripts/pnglibconf.h.prebuilt pnglibconf.h
cat > row.c <<'C'
#include "pngpriv.h"

unsigned unfilter(unsigned char *data, unsigned width, unsigned depth, int filter) {
    png_struct state = {0};
    png_row_info info = {0};
    state.pixel_depth = info.pixel_depth = depth;
    info.width = width;
    info.rowbytes = (width*depth+7)/8;
    png_read_filter_row(&state,&info,data,data+info.rowbytes,filter);
    return info.rowbytes;
}
C
flags=(-O2 -DNDEBUG -I. -I../zlib-1.3.1)
for source in row png pngrutil; do
    "$CLANG" "${flags[@]}" -c -emit-llvm "$source.c" -o "$source.bc"
done
"$LLVM_LINK" row.bc png.bc pngrutil.bc -o all.bc
"$OPT" -passes=internalize,globaldce \
    --internalize-public-api-list=unfilter,png_sig_cmp,png_get_uint_32,png_get_int_32,png_get_uint_16 \
    -S all.bc -o linked.ll
"$remelt" check linked.ll
cat > oracle.c <<'C'
#include <png.h>
#include <stdio.h>
#include <string.h>

unsigned unfilter(unsigned char *, unsigned, unsigned, int);
static void bytes(const unsigned char *data, size_t n) {
    for (size_t k = 0; k < n; ++k) printf("%02x", (unsigned)data[k]);
}
int main(void) {
    static const unsigned depths[] = {1, 2, 4, 8, 16, 24, 32, 48, 64};
    static const unsigned widths[] = {1, 2, 7, 16, 33, 65};
    for (size_t i = 0; i < sizeof depths / sizeof depths[0]; ++i)
        for (size_t j = 0; j < sizeof widths / sizeof widths[0]; ++j)
            for (int filter = 0; filter <= 4; ++filter)
                for (unsigned seed = 0; seed < 3; ++seed) {
                    unsigned width = widths[j], depth = depths[i];
                    size_t n = (width * depth + 7) / 8;
                    unsigned char data[2 * 65 * 8];
                    for (size_t k = 0; k < 2*n; ++k)
                        data[k] = seed == 0 ? 0 : seed == 1 ? 255 : k * 41 + k*k * 37 + width;
                    printf("unfilter %u %u %d %zu ", width, depth, filter, n);
                    bytes(data, 2*n);
                    if (unfilter(data, width, depth, filter) != n) return 1;
                    putchar(' ');
                    bytes(data, 2*n);
                    putchar('\n');
                }
    for (unsigned pos = 0; pos <= 8; ++pos) {
        unsigned char data[8] = {137, 80, 78, 71, 13, 10, 26, 10};
        if (pos < 8) data[pos] ^= 255;
        for (size_t start = 0; start <= 8; ++start)
            for (size_t count = 0; count <= 9; ++count) {
                int r = png_sig_cmp(data, start, count);
                printf("png_sig_cmp %zu %zu %d ", start, count, (r > 0) - (r < 0));
                bytes(data, 8);
                putchar('\n');
            }
    }
    for (unsigned i = 0; i < 256; ++i) {
        unsigned char data[4] = {i, i*19, i*29, i*47};
        if (i == 128) memset(data+1, 0, 3);
        if (i == 255) memset(data, 255, 4);
        printf("png_get_uint_16 %u ", (unsigned)(png_get_uint_16)(data));
        bytes(data, 4);
        printf("\npng_get_uint_32 %u ", (unsigned)(png_get_uint_32)(data));
        bytes(data, 4);
        printf("\npng_get_int_32 %u ", (unsigned)(png_get_int_32)(data));
        bytes(data, 4);
        putchar('\n');
    }
    return ferror(stdout);
}
C
"$CLANG" "${flags[@]}" -ffunction-sections -fdata-sections -Wl,--gc-sections -fuse-ld=mold \
    oracle.c row.c png.c pngrutil.c -o native
./native >answers
args=()
if [[ $1 == --interpret ]]; then
    args=(--extern "remelt=$library")
    cat > probe.rs <<'RS'
#![forbid(unsafe_code)]
fn main() {
    let mut m = remelt::parser::parse(&std::fs::read_to_string("linked.ll").unwrap()).unwrap();
    for optimized in [false, true] {
        if optimized {
            remelt::opt::promote(&mut m);
            remelt::opt::narrow_unsigned(&mut m);
            remelt::opt::fold(&mut m);
        }
        compare(|name, data, args, fuel| remelt::interpreter::run_with_buffer(&m, name, data, args, fuel));
    }
}
RS
else
    if [[ $1 == --opt ]]; then args=(--opt); fi
    "$remelt" emit linked.ll "${args[@]}" -o probe.rs
    echo 'fn main() { compare(run_with_buffer); }' >> probe.rs
    args=()
fi
cat >> probe.rs <<'RS'
fn compare<E: std::fmt::Debug>(run: impl Fn(&str, &mut [u8], &[u64], u64) -> Result<u64, E>) {
    fn bytes(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i+2],16).unwrap()).collect()
    }
    let answers = std::fs::read_to_string("answers").unwrap();
    let mut counts = [0;3];
    for row in answers.lines() {
        let mut words = row.split_ascii_whitespace();
        let name = words.next().unwrap();
        let (index, arity) = match name {
            "unfilter" => (0, 3),
            "png_sig_cmp" => (1, 2),
            "png_get_uint_16" | "png_get_uint_32" | "png_get_int_32" => (2, 0),
            _ => panic!("{name}"),
        };
        let args: Vec<u64> = words.by_ref().take(arity).map(|s| s.parse().unwrap()).collect();
        let result: i64 = words.next().unwrap().parse().unwrap();
        let mut data = bytes(words.next().unwrap());
        let expected = if index == 0 { bytes(words.next().unwrap()) } else { data.clone() };
        assert!(words.next().is_none());
        let raw = run(name, &mut data, &args, 1_000_000).unwrap();
        let got = if index == 1 { (raw as i32).signum() as i64 } else { raw as i64 };
        assert_eq!(got, result, "{name} {args:?}");
        assert_eq!(data, expected, "{name} {args:?}");
        counts[index] += 1;
    }
    assert_eq!(counts, [810,810,768]);
    println!("libpng matched 810 scanlines, 810 signature comparisons and 768 integer reads");
}
RS
rustc --edition=2024 -Dwarnings -C codegen-units=32 -C link-arg=-fuse-ld=mold "${args[@]}" probe.rs -o probe
./probe
