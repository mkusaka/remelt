#!/usr/bin/env bash
# Exercise the original QOI encoder and decoder with both pixel layouts.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/compare-guest.sh
: "${CLANG:=clang}" "${QOI_OPT:=2}"
case ${1:-} in
    --all) modes=(--interpret --whole --opt);;
    --interpret|--whole|--opt) modes=("$1");;
    *) echo 'Use --all, --interpret, --whole or --opt' >&2; exit 2;;
esac
case $QOI_OPT in 0|1|2|3|s|z) ;; *) echo 'Invalid QOI_OPT' >&2; exit 2;; esac
if [[ -n ${QOI_ARCHIVE:-} ]]; then QOI_ARCHIVE=$(realpath "$QOI_ARCHIVE"); fi
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
revision=ffb2d2cb74a1de60819b21b939f7209aa53e91c1
if [[ -n ${QOI_ARCHIVE:-} ]]; then
    cp "$QOI_ARCHIVE" source.tar.gz
else
    curl -fsSL --retry 2 --max-time 60 "https://codeload.github.com/phoboslab/qoi/tar.gz/$revision" -o source.tar.gz
fi
echo '3f1b2df41d4fecdc25a18c2f6a2add3182601a2182245d67da6aeb575e3a7724  source.tar.gz' | sha256sum -c --status
tar -xzf source.tar.gz "qoi-$revision/qoi.h"
cd "qoi-$revision"
cat > client.c <<'C'
#define QOI_IMPLEMENTATION
#define QOI_NO_STDIO
#include "qoi.h"
#include <stdlib.h>
#include <string.h>

unsigned encode(unsigned char *data, unsigned width, unsigned height,
                unsigned channels, unsigned space) {
    qoi_desc desc = {width, height, channels, space};
    int size = 0;
    void *encoded = qoi_encode(data, &desc, &size);
    if (!encoded) return 0;
    memcpy(data + width * height * channels, encoded, size);
    free(encoded);
    return size;
}

unsigned decode(unsigned char *data, int size, int channels) {
    qoi_desc desc;
    void *pixels = qoi_decode(data, size, &desc, channels);
    if (!pixels) return 0;
    unsigned n = desc.width * desc.height * (channels ? channels : desc.channels);
    unsigned char *out = data + size;
    memcpy(out, &desc.width, 4);
    memcpy(out+4, &desc.height, 4);
    out[8] = desc.channels;
    out[9] = desc.colorspace;
    memcpy(out+10, pixels, n);
    free(pixels);
    return n + 10;
}
C
"$CLANG" "-O$QOI_OPT" -S -emit-llvm client.c -o linked.ll
"$remelt" check linked.ll
cat > oracle.c <<'C'
#include <stdio.h>
#include <string.h>
unsigned encode(unsigned char *, unsigned, unsigned, unsigned, unsigned);
unsigned decode(unsigned char *, int, int);

static void hex(const unsigned char *data, unsigned n) {
    for (unsigned i = 0; i < n; ++i) printf("%02x", (unsigned)data[i]);
    putchar(' ');
}

int main(void) {
    const unsigned sizes[][2] = {{1,1}, {7,5}, {62,1}, {63,1}, {17,9}};
    for (unsigned channels = 3; channels <= 4; ++channels)
    for (unsigned space = 0; space <= 1; ++space)
    for (unsigned s = 0; s < sizeof sizes / sizeof sizes[0]; ++s)
    for (unsigned style = 0; style < 5; ++style) {
        unsigned w = sizes[s][0], h = sizes[s][1], count = w*h;
        unsigned char region[4096], stream[4096];
        for (unsigned i = 0; i < count; ++i) {
            unsigned char *p = region + channels*i;
            for (unsigned k = 0; k < channels; ++k) {
                switch (style) {
                    case 0: p[k] = 0; break;
                    case 1: p[k] = i; break;
                    case 2: p[k] = i*13 + k; break;
                    case 3: p[k] = (i%4)*67 + 3*k; break;
                    default: p[k] = 233*i*i + 23*k*i + 47*k;
                }
            }
            if (channels == 4 && style < 3) p[3] = 255;
        }
        printf("%u %u %u %u ", w, h, channels, space);
        hex(region, count * channels);
        unsigned n = encode(region,w,h,channels,space);
        if (!n || n > count*(channels+1)+22) return 1;
        memcpy(stream, region + count*channels, n);
        hex(stream, n);
        const int outputs[] = {0,3,4};
        for (int j = 0; j < 3; ++j) {
            unsigned len = decode(stream, n, outputs[j]);
            if (!len) return 2;
            hex(stream+n, len);
        }
        putchar('\n');
    }
    return ferror(stdout);
}
C
"$CLANG" "-O$QOI_OPT" -fuse-ld=mold client.c oracle.c -o native
./native > answers
cat > compare.rs <<'RS'
fn compare(run: impl Fn(&str, &mut [u8], &[u64], u64) -> Result<u64, String>) {
    fn bytes(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i+2],16).unwrap()).collect()
    }
    let check = |name: &str, input: &[u8], args: &[u64], output: &[u8]| {
        let mut data = input.to_vec();
        data.resize(input.len()+output.len()+8, 165);
        let mut expected = data.clone();
        expected[input.len()..input.len()+output.len()].copy_from_slice(output);
        assert_eq!(run(name, &mut data, args, 2_000_000), Ok(output.len() as u64), "{name} {args:?}");
        assert_eq!(data, expected, "{name} {args:?}");
    };
    let mut tags = [false;6];
    let answers = std::fs::read_to_string("answers").unwrap();
    assert_eq!(answers.lines().count(), 100);
    for row in answers.lines() {
        let mut words = row.split_ascii_whitespace();
        let args: Vec<u64> = words.by_ref().take(4).map(|s| s.parse().unwrap()).collect();
        let raw = bytes(words.next().unwrap());
        let stream = bytes(words.next().unwrap());
        check("encode", &raw, &args, &stream);
        assert_eq!(&stream[..4], b"qoif");
        assert_eq!(&stream[stream.len()-8..], &[0,0,0,0,0,0,0,1]);
        let mut i = 14;
        while i < stream.len()-8 {
            let tag = match stream[i] { 254 => 4, 255 => 5, v => usize::from(v >> 6) };
            tags[tag] = true;
            i += [1,1,2,1,4,5][tag];
        }
        assert_eq!(i, stream.len()-8);
        for channels in [0,3,4] {
            let out = bytes(words.next().unwrap());
            let mut original = Vec::new();
            original.extend_from_slice(&(args[0] as u32).to_le_bytes());
            original.extend_from_slice(&(args[1] as u32).to_le_bytes());
            original.extend([args[2] as u8, args[3] as u8]);
            let requested = if channels == 0 { args[2] } else { channels };
            for pixel in raw.chunks_exact(args[2] as usize) {
                original.extend_from_slice(&pixel[..3]);
                if requested == 4 {
                    original.push(pixel.get(3).copied().unwrap_or(255));
                }
            }
            assert_eq!(original, out);
            check("decode", &stream, &[stream.len() as u64, channels], &out);
        }
        assert!(words.next().is_none());
    }
    assert!(tags.into_iter().all(|used| used));
    println!("QOI matched 100 encodes and 300 decodes across all six chunk types");
}
RS
run_comparisons
