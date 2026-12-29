#!/usr/bin/env bash
# Exercise three unchanged musl translation units through one generated archive.
set -euo pipefail
umask 077
script_dir=$(cd "$(dirname "$0")" && pwd)
if [[ -n ${REMELT:-} ]]; then
    compiler=$(realpath "$REMELT")
else
    compiler=$(
        cd "$(dirname "$0")/.."
        cargo build --offline --locked --quiet --bin remelt
        realpath "${CARGO_TARGET_DIR:-target}/debug/remelt"
    )
fi
revision=0784374d561435f7c787a555aeab8ede699ed298
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fetch() {
    local name=$1 sha=$2 source=$3
    if [[ -n $source ]]; then
        cp "$source" "$work/$name.c"
    else
        curl -fsSL --max-time 60 --retry 2 \
            "https://raw.githubusercontent.com/ifduyue/musl/$revision/src/string/$name.c" -o "$work/$name.c"
    fi
    printf '%s  %s\n' "$sha" "$work/$name.c" | sha256sum --check --status
}
fetch memcmp 826b1b5e84d3c0fb68be827c051f6dc0d67da17ee3a444e94be0e5360586916f "${MUSL_MEMCMP_SOURCE:-}"
fetch strncmp df801c43304b27dcda67f219a7a3ca34a8fb06f4e63d21e8a6bcb36b03c3c012 "${MUSL_STRNCMP_SOURCE:-}"
fetch memmove 1304f9ddfc18594f5d9a84691892b9fdaf3be8ecc6d7f365c691abb138eaf74e "${MUSL_MEMMOVE_SOURCE:-}"
cd "$work"

# Prefix only the native oracle so it cannot replace libc in the test process.
for f in strncmp memcmp memmove; do
    clang -O2 -fno-builtin -c "$f.c" -o "$f.o"
    objcopy --redefine-sym "$f=musl_$f" "$f.o"
done
cat > client.c <<'C'
#include "remelt.h"
#include <assert.h>
#include <stddef.h>
#include <stdio.h>

void *musl_memmove(void *, const void *, size_t);
int musl_memcmp(const void *, const void *, size_t);
int musl_strncmp(const char *, const char *, size_t);
static uint8_t input[128], output[128];
static uint64_t id;
static unsigned tests, moves;

static void move(size_t dst, size_t src, size_t n) {
    assert(src + n <= sizeof input && dst + n <= sizeof input);
    for (unsigned i = 0; i < sizeof input; ++i) input[i] = (uint8_t)(i * 37 + n);
    assert(remelt_buffer_copy_in(id, 0, input, sizeof input) == REMELT_OK);
    struct remelt_result_memmove moved = remelt_region_call_memmove(50000, id, dst, src, n);
    assert(moved.status == REMELT_OK && moved.value == dst);
    assert(musl_memmove(input + dst, input + src, n) == input + dst);
    assert(remelt_buffer_copy_out(id, 0, output, sizeof output) == REMELT_OK);
    assert(musl_memcmp(output, input, sizeof input) == 0);
    ++moves;
}

static void compare(size_t first, size_t second, size_t n) {
    assert(first + n <= sizeof input && second + n <= sizeof input);
    struct remelt_result_strncmp a = remelt_region_call_strncmp(50000, id, first, second, n);
    struct remelt_result_memcmp b = remelt_region_call_memcmp(50000, id, first, second, n);
    assert(a.status == REMELT_OK && b.status == REMELT_OK);
    assert(a.value == (uint32_t)musl_strncmp((const char *)input + first, (const char *)input + second, n));
    assert(b.value == (uint32_t)musl_memcmp(input + first, input + second, n));
    ++tests;
}

int main(void) {
    id = remelt_buffer_new(sizeof input);
    assert(id);
    for (unsigned i = 0; i < 256; ++i) {
        input[0] = i;
        assert(remelt_buffer_write(id, 0, i) == REMELT_OK);
        for (unsigned j = 0; j < 256; ++j) {
            input[64] = j;
            assert(remelt_buffer_write(id, 64, j) == REMELT_OK);
            compare(0, 64, 1);
        }
    }
    for (unsigned n = 0; n <= 64; ++n) {
        for (unsigned i = 0; i < 64; ++i) input[i] = input[i + 64] = (uint8_t)(i * 37 + 1);
        assert(remelt_buffer_copy_in(id, 0, input, sizeof input) == REMELT_OK);
        compare(0, 64, n);
        compare(1, 2, n);
        compare(3, 3, n);
        for (unsigned j = 0; j < n; ++j) {
            input[j] = 0;
            input[j + 64] = 255;
            assert(remelt_buffer_copy_in(id, 0, input, sizeof input) == REMELT_OK);
            compare(0, 64, n);
            compare(64, 0, n);
            input[j] = input[j + 64] = (uint8_t)(j * 37 + 1);
        }
    }
    assert(tests == 69891);
    assert(remelt_buffer_copy_in(id, 0, input, sizeof input) == REMELT_OK);
    assert(remelt_region_call_strncmp(50000, id, 128, 128, 0).status == REMELT_OK);
    assert(remelt_region_call_strncmp(50000, id, 129, 0, 0).status == REMELT_TRAP);
    assert(remelt_region_call_memcmp(50000, id, 128, 0, 1).status == REMELT_TRAP);
    assert(remelt_region_call_memcmp(1, id, 0, 0, 1).status == REMELT_OUT_OF_FUEL);
    assert(remelt_buffer_copy_out(id, 0, output, sizeof output) == REMELT_OK);
    assert(musl_memcmp(input, output, sizeof input) == 0);
    for (size_t n = 0; n <= 64; ++n) {
        move(0, 64, n);
        move(64, 0, n);
        move(3, 3, n);
        for (size_t i = 1; i <= 16; ++i) {
            move(1, i + 1, n);
            move(i + 1, 1, n);
        }
    }
    move(sizeof input, sizeof input, 0);
    assert(moves == 2276);
    assert(remelt_buffer_free(id) == REMELT_OK);
    printf("Direct memmove passed %u destination and full-region checks\n", moves);
    printf("Direct memcmp and strncmp passed %u comparisons each\n", tests);
}
C
for level in 0 2; do
    echo "Checking C region calls for musl -O$level"
    for f in strncmp memcmp memmove; do
        clang "-O$level" -fno-builtin -S -emit-llvm "$f.c" -o "$f.ll"
    done
    "$compiler" emit strncmp.ll --link memcmp.ll --link memmove.ll --opt --emit c-abi -o package
    python3 package/build.py
    clang -std=c11 -O2 -Wall -Wextra -Werror -fuse-ld=mold -Ipackage client.c \
        strncmp.o memcmp.o memmove.o package/libremelt.a -pthread -ldl -lm -o consumer
    readelf -p .comment consumer | grep -q 'mold '
    ./consumer
    if [[ ${1:-} == --bench && $level == 2 ]]; then
        clang -std=c11 -O2 -Wall -Wextra -Werror -fuse-ld=mold -Ipackage "$script_dir/bench-region.c" \
            strncmp.o memcmp.o memmove.o package/libremelt.a -pthread -ldl -lm -o bench
        for _ in 1 2 3; do ./bench; done > samples
        python3 - <<'PYTHON'
from collections import defaultdict
from statistics import median

samples = defaultdict(list)
with open("samples", encoding="ascii") as source:
    for row in source:
        n, size, mode, value = row.split()
        samples[int(n), int(size), int(mode)].append(float(value))
print("Median thread CPU ns/call (21 samples)")
for n, size in ((64, 128), (64, 4096), (1024, 2048)):
    rows = [samples[n, size, mode] for mode in range(9)]
    if any(len(row) != 21 for row in rows):
        raise SystemExit("incomplete region timings")
    print(f"{n} bytes, {size}-byte region, whole host in+out {median(rows[8]):.2f}")
    for i, name in enumerate(("memcmp", "strncmp", "disjoint memmove", "overlapping memmove")):
        native, guest = map(median, rows[2*i:2*i+2])
        print(f"{name}: native {native:.2f}, region {guest:.2f}")
PYTHON
    fi
    rm -rf package
done
