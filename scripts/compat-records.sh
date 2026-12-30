#!/usr/bin/env bash
# Compare record returns and sorted records with native musl. Replay the
# upstream bsearch client both with musl and the built-in guest definition.
set -euo pipefail
umask 077
if [[ -n ${REMELT:-} ]]; then
    compiler=$(realpath "$REMELT")
else
    compiler=$(
        cd "$(dirname "$0")/.."
        cargo build --offline --locked --quiet --bin remelt
        realpath "${CARGO_TARGET_DIR:-target}/debug/remelt"
    )
fi
bench=
if [[ ${1:-} == --bench ]]; then
    shift
    bench=$(realpath "$(dirname "$0")/bench-records.py")
    if [[ -n ${REMELT_BASELINE:-} ]]; then REMELT_BASELINE=$(realpath "$REMELT_BASELINE"); fi
    if (( $# == 0 )); then set -- 2; fi
fi
if (( $# == 0 )); then set -- 0 2; fi
for level in "$@"; do
    case "${level#-O}" in
        0|2) ;;
        *) echo 'Expected Clang levels 0 or 2' >&2; exit 2 ;;
    esac
done
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fetch() {
    local root=$1 repo=$2 revision=$3 path=$4 sha=$5 dest="$work/${4##*/}"
    if [[ -n $root ]]; then
        cp "$root/$path" "$dest"
    else
        curl -fsSL --max-time 60 --retry 2 \
            "https://raw.githubusercontent.com/$repo/$revision/$path" -o "$dest"
    fi
    printf '%s  %s\n' "$sha" "$dest" | sha256sum --check --status
}
musl=0784374d561435f7c787a555aeab8ede699ed298
emscripten=ab283022f41d6c179f21bd97e3e520fbc09004e1
fetch "${MUSL_ROOT:-}" ifduyue/musl "$musl" src/stdlib/div.c \
    7ff1bca64c5a9a625819e138ad0de98d3888cf853d5a24d2ea5c2e9c7a0aa987
fetch "${MUSL_ROOT:-}" ifduyue/musl "$musl" src/stdlib/ldiv.c \
    9dfb239a258ea96be56a7f264898cb91d480b4290848c8f97477a162952b5df0
fetch "${MUSL_ROOT:-}" ifduyue/musl "$musl" src/stdlib/lldiv.c \
    ff228ea90ce6ce6f1c63d4bf51294b41b24363a716dc23b2f25a411758ca2ef9
fetch "${MUSL_ROOT:-}" ifduyue/musl "$musl" src/stdlib/bsearch.c \
    91d170a3505dff3d9605e241122ba60d0c4e98b0d0fd6b30ee6a726f70045189
fetch "${EMSCRIPTEN_ROOT:-}" emscripten-core/emscripten "$emscripten" test/core/test_bsearch.c \
    624682a3cc23c9555ecbc0581484a996433a01d9b9076c2397ea38f21a2b1710
fetch "${EMSCRIPTEN_ROOT:-}" emscripten-core/emscripten "$emscripten" test/core/test_bsearch.out \
    cbe9ca43a460811bb6cfe065eacb44c83f7ac265cdb3ced581fa616ccf1772d6
cd "$work"
# The upstream expected output omits the final newline.
{ cat test_bsearch.out; printf '\n'; } > expected
cat > order.h <<'C'
#ifndef ORDER_H
#define ORDER_H
#include <stdlib.h>
#include <stdint.h>
uint64_t ordered(unsigned int seed);
int64_t observe(unsigned int);
#endif
C
cat > order.c <<'C'
#include "order.h"

static int compare(const void *left, const void *right) {
    const ldiv_t *a = left, *b = right;
    if (a->quot != b->quot) return (a->quot > b->quot) - (a->quot < b->quot);
    return (a->rem > b->rem) - (a->rem < b->rem);
}

uint64_t ordered(unsigned seed) {
    ldiv_t data[17];
    unsigned n = seed % 18, state = seed;
    for (unsigned i = 0; i < n; ++i) {
        state = state * 1664525u + 1013904223u;
        data[i] = ldiv((long)(state >> 19) - 4096, 17);
    }
    ldiv_t needle = ldiv(9192, 17);
    if (n && seed % 3) needle = data[n/2];
    qsort(data, n, sizeof data[0], compare);
    ldiv_t *hit = bsearch(&needle, data, n, sizeof data[0], compare);
    uint64_t h = hit ? 1 : 0;
    for (unsigned i = 0; i < n; ++i) {
        h = h * 31 + (uint64_t)data[i].quot;
        h = h * 31 + (uint64_t)data[i].rem;
    }
    return h;
}
C
cat > observe.c <<'C'
#include <stdarg.h>
#include <stdint.h>
extern int main(void);
static int64_t samples[10];
static unsigned int count;
int printf(const char *format, ...) {
    int64_t result = INT64_MIN;
    if (format[0] == '%' && format[1] == 'd' && format[2] == '\n' && format[3] == 0) {
        va_list args;
        va_start(args, format);
        result = (int32_t)va_arg(args, unsigned int);
        va_end(args);
    } else if (format[0] == 'n' && format[1] == 'u' && format[2] == 'l' &&
               format[3] == 'l' && format[4] == '\n' && format[5] == 0) {
        result = INT64_MAX;
    }
    if (count < 10) samples[count] = result;
    ++count;
    return 0;
}
int64_t observe(unsigned int i) {
    count = 0;
    if (i >= 10 || main() != 0 || count != 10) return INT64_MIN;
    return samples[i];
}
C
cat > client.c <<'C'
#include "order.h"
#include <assert.h>
#include <inttypes.h>
#include <limits.h>
#include <stdio.h>
_Static_assert(sizeof(long) == 8 && sizeof(ldiv_t) == 16 && sizeof(lldiv_t) == 16,
               "LP64 required");
int main(void) {
    static const int small[] = {
        INT_MIN, INT_MIN+1, -65537, -4097, -17, -1, 0, 1, 17, 4097,
        65537, INT_MAX-1, INT_MAX
    };
    for (size_t i=0; i<sizeof small / sizeof *small; ++i) {
        for (size_t j=0; j<sizeof small / sizeof *small; ++j) {
            int a=small[i], b=small[j];
            if (!b || (a == INT_MIN && b == -1)) continue;
            div_t x = div(a,b);
            assert(x.quot == a/b && x.rem == a%b);
            printf("%d %d\n", x.quot, x.rem);
        }
    }
    static const long values[] = {
        LONG_MIN, LONG_MIN+1, -4294967297L, -4097, -17, -1, 0, 1, 17, 4097,
        4294967297L, LONG_MAX-1, LONG_MAX
    };
    for (size_t i=0; i<sizeof values / sizeof *values; ++i) {
        for (size_t j=0; j<sizeof values / sizeof *values; ++j) {
            long a=values[i], b=values[j];
            if (!b || (a == LONG_MIN && b == -1)) continue;
            ldiv_t x = ldiv(a,b);
            lldiv_t y = lldiv(a,b);
            assert(x.quot == a/b && x.rem == a%b);
            assert(y.quot == a/b && y.rem == a%b);
            printf("%ld %ld %lld %lld\n", x.quot, x.rem, y.quot, y.rem);
        }
    }
    for (unsigned i=0; i<72; i++) printf("%" PRIu64 "\n", ordered(i));
}
C
cat > results.c <<'C'
#include "order.h"
#include <inttypes.h>
#include <stdio.h>
int main(void) {
    for (unsigned i=0; i<10; ++i) {
        int64_t value = observe(i);
        if (value == INT64_MIN) return 1;
        if (value == INT64_MAX) puts("null");
        else printf("%" PRId64 "\n", value);
    }
}
C
cat > profile.json <<'JSON'
{"div": {}, "ldiv": {}, "lldiv": {}, "ordered": {"fuel": 500000}, "observe": {"fuel": 500000}}
JSON
# Compile this downstream client once and relink its unchanged object file.
clang -std=c11 -O1 -fno-builtin -Wall -Wextra -Werror -c client.c -o client.o
nm -u client.o > imports
for symbol in div ldiv lldiv ordered; do grep -Eq " U $symbol$" imports; done
for level in "$@"; do
    opt="-O${level#-O}"
    for unit in div ldiv lldiv bsearch test_bsearch order observe; do
        clang -std=c11 "$opt" -fno-builtin -fno-inline -fno-vectorize -fno-slp-vectorize \
            -emit-llvm -c "$unit.c" -o "$unit.bc"
    done
    if [[ -n $bench ]]; then
        llvm-link -S ldiv.bc lldiv.bc bsearch.bc order.bc -o ordered.ll
        python3 "$bench" "$compiler" "${REMELT_BASELINE:-}" "$opt"
        continue
    fi
    clang -fuse-ld=mold test_bsearch.bc bsearch.bc -o upstream
    ./upstream > native-search
    cmp expected native-search
    clang -fuse-ld=mold client.o div.bc ldiv.bc lldiv.bc bsearch.bc order.bc -o native
    ./native > reference
    test "$(wc -l < reference)" = 382

    llvm-link -S test_bsearch.bc observe.bc -o model.ll
    grep -Eq '^declare .*@bsearch\(' model.ll
    python3 - "$compiler" <<'PY'
import subprocess
import sys
from pathlib import Path
expected = Path("test_bsearch.out").read_text().splitlines()
if len(expected) != 10:
    sys.exit("wrong expected line count")
for index, word in enumerate(expected):
    bits = int(subprocess.check_output([sys.argv[1], "run", "model.ll", "--fuel", "500000",
                                        "--", "observe", str(index)]))
    value = 2**63 - 1 if word == "null" else int(word) % 2**64
    if bits != value:
        sys.exit(f"guest bsearch mismatch at index {index}")
PY
    llvm-link -S model.ll bsearch.bc div.bc ldiv.bc lldiv.bc order.bc -o full.ll
    grep -Eq '^define .*@bsearch\(' full.ll
    grep -Eq '^declare .*@qsort\(' full.ll
    "$compiler" emit full.ll --emit c-abi --opt -o package
    python3 package/bindings.py order.h profile.json --object
    python3 package/build.py
    for file in client.o results.c; do
        clang -std=c11 -fuse-ld=mold "$file" package/remelt_bindings.o package/libremelt.a \
            -pthread -ldl -lm -o bound
        readelf -p .comment bound | grep -q 'mold '
        if [[ $file == client.o ]]; then
            ./bound > translated
            cmp reference translated
        else
            ./bound > search
            cmp native-search search
        fi
    done
    printf '%s matched 155 division pairs per integer width, 72 sorted arrays and 10 upstream search results\n' "$opt"
    rm -rf package
done
