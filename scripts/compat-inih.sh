#!/usr/bin/env bash
# Compare glibc C locale data and inih's event stream with native C.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/compare-guest.sh
: "${CLANG:=clang}" "${LLVM_LINK:=llvm-link}" "${OPT:=opt}" "${INIH_OPT:=2}"
case ${1:-} in
    --all) modes=(--interpret --whole --opt);;
    --interpret|--whole|--opt) modes=("$1");;
    *) echo 'Use --all, --interpret, --whole or --opt' >&2; exit 2;;
esac
case $INIH_OPT in 0|1|2|3|s|z) ;; *) echo 'Invalid INIH_OPT' >&2; exit 2;; esac
if [[ -n ${INIH_ARCHIVE:-} ]]; then INIH_ARCHIVE=$(realpath "$INIH_ARCHIVE"); fi
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
export LC_ALL=C
if [[ -n ${INIH_ARCHIVE:-} ]]; then
    cp "$INIH_ARCHIVE" source.tar.gz
else
    curl -fsSL --retry 2 --max-time 60 https://codeload.github.com/benhoyt/inih/tar.gz/refs/tags/r58 -o source.tar.gz
fi
echo 'e79216260d5dffe809bda840be48ab0eec7737b2bb9f02d2275c1b46344ea7b7  source.tar.gz' | sha256sum -c --status
tar -xzf source.tar.gz
cat >client.c <<'C'
#include "ini.h"
#include <ctype.h>
#include <stdint.h>
#include <string.h>

typedef struct {
    unsigned char *out;
    unsigned count, stop;
} events;

static int handler(void *user, const char *section, const char *name, const char *value) {
    events *e = user;
    if (e->count == e->stop)
        return 0;
    ++e->count;
    do { *e->out++ = *section; } while (*section++);
    do { *e->out++ = *name; } while (*name++);
    do { *e->out++ = *value; } while (*value++);
    return 1;
}

/* Fixed 1024-byte input. At most 24 events, each with two names up
   to 199 bytes and one value up to 199 bytes. */
uint64_t parse(unsigned char *data, unsigned stop) {
    events e = {data + 1024, 0, stop < 24 ? stop : 24};
    int status = ini_parse_string((const char *)data, handler, &e);
    return (uint64_t)(unsigned)status << 32 | e.count;
}

unsigned tables(unsigned char *data) {
    memcpy(data, *__ctype_b_loc() - 128, 384 * 2);
    memcpy(data + 768, *__ctype_tolower_loc() - 128, 384 * 4);
    return 2304;
}
C
cat >oracle.c <<'C'
#include <stdint.h>
#include <stdio.h>
#include <string.h>

uint64_t parse(unsigned char *, unsigned);
unsigned tables(unsigned char *);

int main(int argc, char **argv) {
    unsigned char data[16384];
    if (tables(data) != 2304 || fwrite(data, 1, 2304, stdout) != 2304)
        return 1;
    for (int i = 1; i < argc; ++i) {
        FILE *f = fopen(argv[i], "rb");
        if (!f) return 2;
        memset(data, 0, 1024);
        if (fread(data, 1, 1024, f) == 1024 || ferror(f) || fclose(f))
            return 3;
        if (fwrite(data, 1024, 1, stdout) != 1) return 4;
        const unsigned limits[] = {0, 1, 3, 24};
        for (unsigned j = 0; j < 4; ++j) {
            memset(data + 1024, 0xa5, sizeof(data) - 1024);
            uint64_t result = parse(data, limits[j]);
            if (fwrite(&result, 8, 1, stdout) != 1 ||
                fwrite(data, sizeof(data), 1, stdout) != 1)
                return 4;
        }
    }
    return fflush(stdout) != 0;
}
C
flags=("-O$INIH_OPT" -Iinih-r58)
"$CLANG" "${flags[@]}" -emit-llvm -c inih-r58/ini.c client.c
"$LLVM_LINK" ini.bc client.bc -o full.bc
"$OPT" -passes=internalize,globaldce -internalize-public-api-list=parse,tables -S full.bc -o linked.ll
"$remelt" check linked.ll
"$CLANG" "${flags[@]}" -fuse-ld=mold inih-r58/ini.c client.c oracle.c -o native
mkdir -p extra
touch extra/empty
printf '\t[section]\r\n a = x ; comment\r\n b: y\r\n' > extra/crlf
printf '\316\261=\316\262\n[\346\235\261\344\272\254]\n\351\253\230=\200\377\n' > extra/utf8
printf 'key\v=\fok\v\n' > extra/spaces
printf 'a=before\0b=after\n' > extra/nul
printf '[%080d]\n%060d=k\n' 1 2 > extra/long
./native inih-r58/tests/*.ini extra/* > answers
cat >compare.rs <<'RS'
fn compare(run: impl Fn(&str, &mut [u8], &[u64], u64) -> Result<u64, String>) {
    let answers = std::fs::read("answers").unwrap();
    let mut tables = [0; 2304];
    assert_eq!(run("tables", &mut tables, &[], 100_000), Ok(2304));
    assert_eq!(tables, answers[..2304]);
    let cases = answers[2304..].chunks_exact(1024 + 4 * 16392);
    assert!(cases.remainder().is_empty());
    assert_eq!(cases.len(), 15);
    for (i, case) in cases.enumerate() {
        let (input, rows) = case.split_at(1024);
        for (stop, row) in [0, 1, 3, 24].into_iter().zip(rows.chunks_exact(16392)) {
            let expected = u64::from_le_bytes(row[..8].try_into().unwrap());
            let mut data = vec![0xa5; 16384];
            data[..1024].copy_from_slice(input);
            assert_eq!(
                run("parse", &mut data, &[stop], 2_000_000),
                Ok(expected),
                "case {i}, limit {stop}"
            );
            assert!(data == row[8..], "event data mismatch in case {i}, limit {stop}");
        }
    }
    println!("inih matched 60 parses and both 384-entry C locale tables");
}
RS
run_comparisons
