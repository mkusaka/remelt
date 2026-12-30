#!/usr/bin/env bash
# Compare the in-memory libyaml scanner and event parser with native C.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${CLANG:=clang}"
: "${LLVM_LINK:=llvm-link}"
: "${OPT:=opt}"
case ${1:-} in --interpret|--whole|--opt) ;; *) echo 'Use --interpret, --whole or --opt' >&2; exit 2;; esac
if [[ -n ${LIBYAML_ARCHIVE:-} ]]; then LIBYAML_ARCHIVE=$(realpath "$LIBYAML_ARCHIVE"); fi
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
if [[ -n ${LIBYAML_ARCHIVE:-} ]]; then
    cp "$LIBYAML_ARCHIVE" source.tar.gz
else
    curl -fsSL --retry 2 --max-time 60 \
        https://codeload.github.com/yaml/libyaml/tar.gz/refs/tags/0.2.5 -o source.tar.gz
fi
echo 'fa240dbf262be053f3898006d502d514936c818e422afdcf33921c63bed9bf2e  source.tar.gz' | sha256sum -c --status
tar -xzf source.tar.gz
cd libyaml-0.2.5
cat > client.c <<'C'
#include <yaml.h>
#include <string.h>

// Write type, little-endian scalar size and the complete scalar. The last
// byte records the parser error, including the zero code for stream end.
static int emit(unsigned char *out, size_t *used, unsigned type,
                const unsigned char *value, size_t length) {
    if (*used > 8188 || length > 8188 - *used) return 0;
    out[(*used)++] = type;
    out[(*used)++] = length;
    out[(*used)++] = length >> 8;
    if (length) memcpy(out + *used, value, length);
    *used += length;
    return 1;
}

size_t scan(unsigned char *data, size_t len) {
    yaml_parser_t parser;
    if (!yaml_parser_initialize(&parser)) return 0;
    yaml_parser_set_input_string(&parser, data, len);
    unsigned char *out = data + len;
    size_t used = 0;
    yaml_token_t item;
    while (yaml_parser_scan(&parser, &item)) {
        yaml_token_type_t type = item.type;
        int ok = type == YAML_SCALAR_TOKEN
            ? emit(out, &used, type, item.data.scalar.value, item.data.scalar.length)
            : emit(out, &used, type, NULL, 0);
        yaml_token_delete(&item);
        if (!ok) {
            yaml_parser_delete(&parser);
            return 0;
        }
        if (type == YAML_STREAM_END_TOKEN) break;
    }
    out[used++] = parser.error;
    yaml_parser_delete(&parser);
    return used;
}

size_t parse(unsigned char *data, size_t len) {
    yaml_parser_t parser;
    if (!yaml_parser_initialize(&parser)) return 0;
    yaml_parser_set_input_string(&parser, data, len);
    unsigned char *out = data + len;
    size_t used = 0;
    yaml_event_t item;
    while (yaml_parser_parse(&parser, &item)) {
        yaml_event_type_t type = item.type;
        int ok = type == YAML_SCALAR_EVENT
            ? emit(out, &used, type, item.data.scalar.value, item.data.scalar.length)
            : emit(out, &used, type, NULL, 0);
        yaml_event_delete(&item);
        if (!ok) {
            yaml_parser_delete(&parser);
            return 0;
        }
        if (type == YAML_STREAM_END_EVENT) break;
    }
    out[used++] = parser.error;
    yaml_parser_delete(&parser);
    return used;
}
C
flags=(-O2 -DNDEBUG -Iinclude -DYAML_VERSION_MAJOR=0 -DYAML_VERSION_MINOR=2
       -DYAML_VERSION_PATCH=5 -DYAML_VERSION_STRING='"0.2.5"')
objects=()
for source in client.c src/*.c; do
    object="${source%.c}.bc"
    "$CLANG" "${flags[@]}" -c -emit-llvm "$source" -o "$object"
    objects+=("$object")
done
"$LLVM_LINK" "${objects[@]}" -o all.bc
"$OPT" -passes=internalize,globaldce --internalize-public-api-list=scan,parse -S all.bc -o linked.ll
"$remelt" check linked.ll
cat > oracle.c <<'C'
#include <stdio.h>
size_t scan(unsigned char *, size_t);
size_t parse(unsigned char *, size_t);
int main(int argc, char **argv) {
    unsigned char data[16384];
    for (int i = 1; i < argc; ++i) {
        FILE *f = fopen(argv[i], "rb");
        if (!f) return 1;
        size_t n = fread(data, 1, 8192, f);
        if (ferror(f) || !feof(f) || fclose(f)) return 2;
        for (int j = 0; j < 2; ++j) {
            size_t used = j ? parse(data, n) : scan(data, n);
            if (!used || used > 8192) return 3;
            printf("%s %s ", j ? "parse" : "scan", argv[i]);
            for (size_t k = 0; k < used; ++k) printf("%02x", (unsigned)data[n+k]);
            putchar('\n');
        }
    }
    return ferror(stdout);
}
C
"$CLANG" "${flags[@]}" -fuse-ld=mold src/*.c client.c oracle.c -o native
mkdir inputs
: > inputs/empty
printf 'v: "line\\nnext"\n' > inputs/escaped
printf '\200' > inputs/invalid
printf '[one,\n' > inputs/missing
printf '%s\n' '---' 'a: &x 15' 'b: *x' '...' '---' 'b: false' > inputs/multi
printf 'name: Earth\nlist: [one, two, three]\n' > inputs/sample
printf '\xff\xfeA\0:\0 \0B\0\n\0' > inputs/utf16
printf '\xfe\xff\0A\0:\0 \0B\0\n' > inputs/utf16be
printf '\xe9\xa1\x8c\xe5\x90\x8d: \xe4\xbe\x8b\n' > inputs/utf8
./native examples/*.yaml inputs/* > answers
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
    let answers = std::fs::read_to_string("answers").unwrap();
    assert_eq!(answers.lines().count(), 36);
    for row in answers.lines() {
        let mut fields = row.split_ascii_whitespace();
        let name = fields.next().unwrap();
        let path = fields.next().unwrap();
        let hex = fields.next().unwrap();
        let input = std::fs::read(path).unwrap();
        let n = input.len();
        let mut data = input.clone();
        data.resize(n + 8192, 165);
        let mut expected = data.clone();
        for i in 0..hex.len()/2 {
            expected[n+i] = u8::from_str_radix(&hex[i*2..i*2+2], 16).unwrap();
        }
        let used = run(name, &mut data, &[n as u64], 20_000_000).unwrap();
        assert_eq!(used * 2, hex.len() as u64, "{name} {path}");
        assert!(data == expected, "{name} {path} differed from native C");
    }
    println!("libyaml 0.2.5 matched 18 token streams and 18 event streams");
}
RS
rustc --edition=2024 -Dwarnings -C codegen-units=32 -C link-arg=-fuse-ld=mold "${args[@]}" probe.rs -o probe
./probe
