#!/usr/bin/env bash
# Compile the upstream header as its own translation unit. Only the native
# oracle records calls. Neither the input C nor its LLVM IR needs an adapter.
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
if (( $# == 0 )); then set -- 0 s; fi
for level in "$@"; do
    case "${level#-O}" in
        0|1|2|3|s|z) ;;
        *) echo 'Expected Clang levels 0, 1, 2, 3, s or z' >&2; exit 2 ;;
    esac
done
revision=25647e692c7906b96ffd2b05ca54c097948e879c
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/test"
for path in jsmn.h test/test.h test/testutil.h test/tests.c; do
    if [[ -n ${JSMN_DIR:-} ]]; then
        cp "$JSMN_DIR/$path" "$work/$path"
    else
        curl -fsSL --max-time 60 --retry 2 \
            "https://raw.githubusercontent.com/zserge/jsmn/$revision/$path" -o "$work/$path"
    fi
done
cd "$work"
sha256sum --check --status <<'HASH'
c04533e9181e1e33baceb0f55ac449b05145bb936e8c68cc77dfe0d8277514fb  jsmn.h
8896660fde7631bd514c431a06807a048c9ea37ad60548d70e32f76831e7ed1e  test/test.h
189ed2b1f1077f63c8e73bcce28bc2c8625c5db814f6637a7c18fc3ac1a78f7b  test/tests.c
81c2e4a9ca467eed450a5b7845f874d0d1e59b4c363f5520625f9e62ee5f588a  test/testutil.h
HASH
cat > native.c <<'C'
#include <stdio.h>
#include <stdlib.h>
#include "jsmn.h"
_Static_assert(sizeof(jsmn_parser)==12 && sizeof(unsigned)==4,"unsupported ABI");
static void put(const void *p, size_t n) {
    if (n && fwrite(p,1,n,stderr)!=n) abort();
}
static int record(jsmn_parser *p,const char *js,size_t n,jsmntok_t *t,unsigned count) {
    unsigned bytes=t ? count*sizeof(*t) : 0;
    unsigned header[]={n,count,t!=NULL,bytes};
    put(header,sizeof header);
    put(js,n);
    put(p,sizeof *p);
    put(t,bytes);
    int r=jsmn_parse(p,js,n,t,count);
    put(&r,sizeof r);
    put(p,sizeof *p);
    put(t,bytes);
    return r;
}
// Initialize unused token storage for byte-for-byte comparisons.
#define malloc(n) calloc(1,(n))
#define jsmn_parse record
#include "test/tests.c"
C
cat > client.c <<'C'
#include "remelt.h"
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void read_bytes(void *p, size_t n) {
    assert(fread(p, 1, n, stdin) == n);
}

int main(void) {
    unsigned nulls = 0;
    for (unsigned i = 0; i < EXPECTED_CALLS; ++i) {
        uint32_t header[4], expected_result;
        read_bytes(header, sizeof header);
        size_t n = header[0], bytes = header[3];
        assert(header[2] <= 1 && (header[2] || !bytes));
        // Layout: parser, input bytes, padding, token array.
        size_t offset = 12 + ((n + 3) & ~(size_t)3);
        size_t size = offset + bytes;
        unsigned char *data = calloc(1, size), *expected = malloc(size);
        assert(data && expected);
        read_bytes(data + 12, n);
        read_bytes(data, 12);
        read_bytes(data + offset, bytes);
        read_bytes(&expected_result, sizeof expected_result);
        memcpy(expected, data, size);
        read_bytes(expected, 12);
        read_bytes(expected + offset, bytes);

        uint64_t id = remelt_buffer_new(size);
        assert(id && remelt_buffer_copy_in(id, 0, data, size) == REMELT_OK);
        struct remelt_result_jsmn_parse result = remelt_region_call_jsmn_parse(
            5000000, id, 0, 12, n, header[2] ? offset : REMELT_REGION_NULL, header[1]);
        if (result.status != REMELT_OK || result.value != expected_result) {
            fprintf(stderr, "Call %u: status %u, result %u, expected %u\n",
                    i, result.status, result.value, expected_result);
            return 1;
        }
        assert(remelt_buffer_copy_out(id, 0, data, size) == REMELT_OK);
        assert(memcmp(expected, data, size) == 0);
        assert(remelt_buffer_free(id) == REMELT_OK);
        nulls += !header[2];
        free(data);
        free(expected);
    }
    assert(getchar() == EOF && feof(stdin) && !ferror(stdin));
    assert(nulls == 10);
    printf("%u parser calls matched, including %u null token pointers\n",
           (unsigned)EXPECTED_CALLS, nulls);
}
C
for mode in default strict links both; do
    flags=()
    expected=92
    if [[ $mode == strict || $mode == both ]]; then
        flags+=(-DJSMN_STRICT=1)
        expected=123
    fi
    if [[ $mode == links || $mode == both ]]; then flags+=(-DJSMN_PARENT_LINKS=1); fi
    clang -O2 -ftrivial-auto-var-init=zero -fuse-ld=mold "${flags[@]}" native.c -o native
    ./native 2> calls
    for level in "$@"; do
        clang "-O${level#-O}" -x c -S -emit-llvm "${flags[@]}" jsmn.h -o parser.ll
        for lowering in default optimized; do
            options=()
            if [[ $lowering == optimized ]]; then options+=(--opt); fi
            echo "JSMN $mode -O${level#-O} $lowering"
            "$compiler" emit parser.ll "${options[@]}" --emit c-abi -o package
            python3 package/build.py
            clang -O2 -std=c11 -Wall -Wextra -Werror -fuse-ld=mold -Ipackage \
                "-DEXPECTED_CALLS=$expected" client.c package/libremelt.a -pthread -ldl -lm -o client
            readelf -p .comment client | grep -q 'mold '
            ./client < calls
            rm -rf package
        done
    done
done
