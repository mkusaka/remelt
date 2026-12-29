#!/usr/bin/env bash
# Exercise a downstream C program using the complete upstream Adler-32 unit.
set -euo pipefail
umask 077
if [[ -n ${REMELT:-} ]]; then REMELT=$(realpath "$REMELT"); fi
if [[ -n ${ZLIB_DIR:-} ]]; then ZLIB_DIR=$(realpath "$ZLIB_DIR"); fi
cd "$(dirname "$0")/.."
if [[ -z ${REMELT:-} ]]; then
    cargo build --locked --offline --quiet --bin remelt
    REMELT=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
fi
if (( $# == 0 )); then set -- 0 2; fi
for level in "$@"; do
    case ${level#-O} in
        0|1|2|3|s|z) ;;
        *) echo 'Expected Clang levels 0, 1, 2, 3, s or z' >&2; exit 2 ;;
    esac
done
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/zlib"
# Use the same pinned snapshot as the Rust comparison, without sourcing
# its build commands. A manifest format change must fail before compilation.
revision=$(sed -n 's/^revision=\([a-f0-9]\{40\}\)$/\1/p' scripts/compat-zlib.sh)
[[ $revision =~ ^[a-f0-9]{40}$ ]]
sed -n '/^    cat > manifest /,/^DIGEST$/p' scripts/compat-zlib.sh |
    sed '1d;$d' > "$work/zlib/manifest"
cd "$work"
(
    cd zlib
    [[ $(wc -l < manifest) == 5 ]]
    while read -r digest file; do
        [[ $digest =~ ^[a-f0-9]{64}$ && $file =~ ^[a-z0-9]+\.[ch]$ ]]
        if [[ -n ${ZLIB_DIR:-} ]]; then
            cp "$ZLIB_DIR/$file" "$file"
        else
            curl -fsSL --max-time 60 --retry 2 \
                "https://raw.githubusercontent.com/madler/zlib/$revision/$file" -o "$file"
        fi
    done < manifest
    sha256sum --check --status manifest || { echo 'zlib digest mismatch' >&2; exit 1; }
)

cat > adapter.c <<'C'
#include "zlib/adler32.c"
/* Remelt accepts a single leading buffer. zlib accepts its seed first. */
unsigned long checksum(const unsigned char *base, unsigned long offset,
                       unsigned long length, unsigned long seed) {
    return adler32_z(seed, base + offset, length);
}
C
cat > client.c <<'C'
#include "remelt_sessions.h"
#include "remelt_aliases.h"
#include "zlib/zlib.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>

enum { SIZE = 11105, FUEL = 50000000 };
static uint8_t input[SIZE], output[SIZE];
static uint64_t sum(uint64_t id, size_t offset, size_t n, uint64_t seed) {
    struct remelt_result_checksum r =
        remelt_buffer_call_checksum(FUEL, id, offset, n, seed);
    assert(r.status == REMELT_OK);
    return r.value;
}
static uint64_t reference(const uint8_t *p, size_t n, uint64_t seed) {
    uint64_t lo = seed & 0xffffu, hi = seed >> 16;
    for (size_t i = 0; i < n; ++i) {
        lo = (lo + p[i]) % 65521;
        hi = (hi + lo) % 65521;
    }
    return (hi << 16) | lo;
}
int main(void) {
    const size_t lengths[] = {0, 1, 2, 7, 8, 9, 15, 16, 17, 5551, 5552, 5553, 11104, SIZE};
    uint64_t id = remelt_buffer_new(SIZE);
    uint64_t session = remelt_session_new();
    assert(id && session && id != session);
    unsigned cases = 0;
    for (unsigned mode = 0; mode < 3; ++mode) {
        for (unsigned i = 0; i < SIZE; ++i)
            input[i] = mode == 0 ? (uint8_t)(i * 29 + 5) : mode == 1 ? 0 : 255;
        assert(remelt_buffer_copy_in(id, 0, input, SIZE) == REMELT_OK);
        assert(remelt_buffer_call_checksum(0, id, 0, SIZE, 1).status == REMELT_OUT_OF_FUEL);
        assert(remelt_buffer_call_checksum(FUEL, id, SIZE, 1, 1).status == REMELT_TRAP);
        for (size_t i = 0; i < sizeof lengths / sizeof *lengths; ++i) {
            size_t n = lengths[i], first = n / 3, tail = n - first;
            uint64_t expected = adler32_z(1, input, n);
            assert(expected == reference(input, n, 1));
            assert(sum(id, 0, n, 1) == expected);
            uint64_t left = sum(id, 0, first, 1);
            uint64_t right = sum(id, first, tail, 1);
            assert(sum(id, first, tail, left) == expected);
            assert(adler32_combine(left, right, tail) == expected);
            struct remelt_result_adler32_combine a =
                remelt_call_adler32_combine(FUEL, left, right, tail);
            struct remelt_result_adler32_combine b =
                remelt_session_call_adler32_combine(session, FUEL, left, right, tail);
            assert(a.status == REMELT_OK && a.value == expected);
            assert(b.status == REMELT_OK && b.value == expected);
            assert(REMELT_SYMBOL_adler32_combine(left, right, tail) == expected);
            ++cases;
        }
        assert(remelt_buffer_copy_out(id, 0, output, SIZE) == REMELT_OK);
        assert(memcmp(input, output, SIZE) == 0);
    }
    assert(remelt_session_free(session) == REMELT_OK);
    assert(remelt_buffer_free(id) == REMELT_OK);
    printf("zlib C consumer passed %u cases\n", cases);
}
C
clang -O2 -c zlib/adler32.c -o native.o
for level in "$@"; do
    level=${level#-O}
    echo "Checking C archive for zlib Adler-32 -O$level"
    clang "-O$level" -S -emit-llvm adapter.c -o adapter.ll
    "$REMELT" emit adapter.ll --opt --emit c-abi -o package
    python3 package/build.py --native --sessions
    clang -O2 -std=c11 -Wall -Wextra -Werror -fuse-ld=mold -Ipackage client.c \
        native.o package/libremelt.a -pthread -ldl -lm -o client
    readelf -p .comment client | grep -q 'mold '
    ./client
    rm -rf package
done
