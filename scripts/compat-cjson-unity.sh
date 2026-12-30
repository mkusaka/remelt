#!/usr/bin/env bash
# Run upstream cJSON assertion bodies with the bundled Unity test runner.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${CLANG:=clang}" "${LLVM_LINK:=llvm-link}" "${OPT:=opt}"
case ${1:---interpret} in
    --interpret) command=run;;
    --verify) command=verify;;
    *) echo 'Use --interpret or --verify' >&2; exit 2;;
esac
if [[ -n ${CJSON_ARCHIVE:-} ]]; then CJSON_ARCHIVE=$(realpath "$CJSON_ARCHIVE"); fi
cargo build --offline --locked --quiet --bin remelt
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
if [[ -n ${CJSON_ARCHIVE:-} ]]; then
    cp "$CJSON_ARCHIVE" source.tar.gz
else
    curl -fsSL --retry 2 --max-time 60 https://codeload.github.com/DaveGamble/cJSON/tar.gz/refs/tags/v1.7.19 -o source.tar.gz
fi
echo '7fa616e3046edfa7a28a32d5f9eacfd23f92900fe1f8ccd988c1662f30454562  source.tar.gz' | sha256sum -c
tar -xzf source.tar.gz
cd cJSON-1.7.19/tests
flags=(-O2 -include unity/examples/unity_config.h -DUNITY_EXCLUDE_SETJMP_H
       '-DUNITY_OUTPUT_CHAR(a)=((void)(a))' '-DUNITY_OUTPUT_FLUSH()=((void)0)')
cat >counts.c <<'C'
#include "unity/src/unity.h"
int suite(void);
int counts(void) {
    int failed = suite();
    if (failed || Unity.TestFailures) return -1;
    return 1000 * Unity.NumberOfTests + Unity.TestIgnores;
}
C
cat >native.c <<'C'
#include <stdio.h>
int counts(void);
int main(void) {
    int n = counts();
    printf("%d\n", n);
    return n < 0;
}
C
# The three README examples only use stdio for diagnostic messages.
# Keep the test assertions and all cJSON calls, suppress console output.
cat >quiet.h <<'C'
#include <stdio.h>
#define printf(...) ((void)0)
#define fprintf(...) ((void)0)
C
# Build immutable fixtures into the test translation unit. Only the
# single-open, whole-file protocol used by upstream read_file is supported.
python3 - <<'PY' >files.h
from pathlib import Path
print(r'''
#include <stdio.h>
#include <string.h>
static const unsigned char *contents;
static long cursor, size;
static FILE *fixture_open(const char *name, const char *mode) {
    if (strcmp(mode,"rb") || contents) return NULL;
''')
paths = list(Path("inputs").glob("test*"))
paths.extend(Path("json-patch-tests") / name for name in
             ["tests.json", "spec_tests.json", "cjson-utils-tests.json"])
for path in sorted(paths):
    data = path.read_bytes()
    print(f'    if (!strcmp(name,"{path}")) {{')
    print('        static const unsigned char data[] = {' + ','.join(map(str,data)) + '};')
    print('        contents=data; size=sizeof(data); cursor=0; return (FILE *)&cursor; }')
print(r'''
    return NULL;
}
static int fixture_seek(FILE *f, long off, int base) {
    if (f != (FILE *)&cursor || off || (base != SEEK_END && base != SEEK_SET)) return -1;
    cursor = base == SEEK_END ? size : 0;
    return 0;
}
static size_t fixture_read(void *out, size_t width, size_t n, FILE *f) {
    if (f != (FILE *)&cursor || width != 1 || cursor || n != (size_t)size) return 0;
    memcpy(out,contents,n);
    cursor = size;
    return n;
}
#define fopen fixture_open
#define fseek fixture_seek
#define ftell(f) ((f) == (FILE *)&cursor ? cursor : -1L)
#define fread fixture_read
#define fclose(f) ((void)(f), contents=NULL, 0)
#include "common.h"
static int fixture_path(char *out, const char *fmt, const char *name) {
    const char *suffix = !strcmp(fmt,"inputs/%s.expected") ? ".expected" : "";
    if (!*suffix && strcmp(fmt,"inputs/%s")) return -1;
    size_t n = strlen(name);
    memcpy(out,"inputs/",7);
    memcpy(out+7,name,n);
    memcpy(out+7+n,suffix,strlen(suffix)+1);
    return (int)(7+n+strlen(suffix));
}
#define sprintf fixture_path
''')
PY
for src in unity/src/unity unity_setup counts; do
    "$CLANG" "${flags[@]}" -emit-llvm -c "$src.c" -o "${src##*/}.bc"
done
"$CLANG" -O2 -emit-llvm -c ../cJSON_Utils.c -o utils.bc
total=0
ignored=0
while read -r name tests skips; do
    echo "$name"
    extra=()
    modules=()
    case "$name" in
        misc_utils_tests) modules=(utils.bc);;
        old_utils_tests) modules=(utils.bc); extra=(-include quiet.h);;
        json_patch_tests) modules=(utils.bc); extra=(-include quiet.h -include files.h);;
        parse_examples) extra=(-include files.h);;
        misc_tests) extra=(-DCJSON_NESTING_LIMIT=16 -DCJSON_CIRCULAR_LIMIT=16);;
        readme_examples) extra=(-include quiet.h);;
    esac
    "$CLANG" "${flags[@]}" "${extra[@]}" -Dmain=suite -emit-llvm -c "$name.c" -o suite.bc
    "$LLVM_LINK" suite.bc "${modules[@]}" unity.bc unity_setup.bc counts.bc -o - |
        "$OPT" -passes='internalize,globaldce' -internalize-public-api-list=counts -S -o linked.ll
    "$CLANG" -O2 -fuse-ld=mold native.c linked.ll -lm -o native
    expected=$(./native)
    test "$expected" = "$((tests*1000+skips))"
    for mode in baseline optimized; do
        args=()
        if [[ $mode == optimized ]]; then args=(--opt); fi
        actual=$("$remelt" "$command" linked.ll --fuel 500000000 "${args[@]}" -- counts)
        if [[ $actual != "$expected" ]]; then
            echo "$name $mode expected $expected, got $actual" >&2
            exit 1
        fi
    done
    total=$((total+tests))
    ignored=$((ignored+skips))
done <<'CASES'
parse_array 4 0
parse_number 6 0
parse_object 4 0
parse_string 6 0
parse_value 7 0
parse_with_opts 6 0
print_array 3 0
print_number 6 1
print_object 3 0
print_string 3 0
print_value 7 0
compare_tests 10 0
minify_tests 7 0
misc_tests 30 0
readme_examples 3 0
cjson_add 31 0
parse_hex4 2 0
parse_examples 15 0
misc_utils_tests 1 0
old_utils_tests 5 0
json_patch_tests 3 0
CASES
echo "cJSON Unity per mode: $((total-ignored)) passed, $ignored ignored"
