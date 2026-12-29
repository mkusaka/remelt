#!/usr/bin/env bash
# Compare unmodified musl memcpy across alignment and tail boundaries.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z ${REMELT:-} ]]; then
    cargo build --offline --locked --quiet --bin remelt
    REMELT="${CARGO_TARGET_DIR:-target}/debug/remelt"
fi
compiler=$(realpath "$REMELT")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
if [[ -n ${MUSL_MEMCPY_SOURCE:-} ]]; then
    cp "$MUSL_MEMCPY_SOURCE" "$work/memcpy.c"
else
    revision=0784374d561435f7c787a555aeab8ede699ed298
    curl -fsSL --max-time 60 --retry 2 \
        "https://raw.githubusercontent.com/ifduyue/musl/$revision/src/string/memcpy.c" -o "$work/memcpy.c"
fi
cd "$work"
echo '1664d565f968b053ac33c5ac615c057a255a5821c8fa510fba61d4f63dee08e9  memcpy.c' | sha256sum --check --status
cat > client.c <<'C'
#include <assert.h>
#include <stdio.h>
#include <string.h>
#include "remelt.h"

void *musl_copy(void *, const void *, size_t);
int main(void) {
    _Alignas(16) unsigned char expected[320], actual[320];
    uint64_t id = remelt_buffer_new(sizeof actual);
    assert(id);
    unsigned count = 0;
    for (unsigned d = 0; d < 8; ++d)
    for (unsigned s = 160; s < 168; ++s)
    for (unsigned n = 0; n <= 128; ++n) {
        for (unsigned i = 0; i < sizeof expected; ++i)
            expected[i] = (unsigned char)(i * 103u + n * 23u);
        assert(remelt_buffer_copy_in(id, 0, expected, sizeof expected) == REMELT_OK);
        assert(musl_copy(expected+d, expected+s, n) == expected+d);
        struct remelt_result_memcpy result = remelt_region_call_memcpy(100000, id, d, s, n);
        assert(result.status == REMELT_OK && result.value == d);
        assert(remelt_buffer_copy_out(id, 0, actual, sizeof actual) == REMELT_OK);
        assert(!memcmp(expected, actual, sizeof actual));
        ++count;
    }
    assert(count == 8256);
    assert(remelt_buffer_free(id) == REMELT_OK);
    printf("musl memcpy passed %u return and full-region comparisons\n", count);
}
C
clang -O2 -fno-builtin -c memcpy.c -o native.o
objcopy --redefine-sym memcpy=musl_copy native.o
for level in 0 2; do
    clang "-O$level" -fno-builtin -S -emit-llvm memcpy.c -o input.ll
    "$compiler" emit input.ll --opt --emit c-abi -o package
    python3 package/build.py
    clang -std=c11 -O2 -Wall -Wextra -Werror -fuse-ld=mold -Ipackage client.c native.o \
        package/libremelt.a -pthread -ldl -lm -o client
    ./client
    rm -rf package
done
