#!/usr/bin/env bash
# Keep exactly the cJSON functions reachable from the client, using LLVM passes.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${CLANG:=clang}" "${LLVM_LINK:=llvm-link}" "${LLVM_OPT:=opt}"
case ${1:-} in --interpret|--whole|--opt) ;; *) echo 'Use --interpret, --whole or --opt' >&2; exit 2;; esac
if [[ -n ${CJSON_ARCHIVE:-} ]]; then CJSON_ARCHIVE=$(realpath "$CJSON_ARCHIVE"); fi
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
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
cd cJSON-1.7.19
cat > tree.c <<'C'
#include "cJSON.h"
int probe(const char *src, int n) {
  cJSON *root=cJSON_CreateObject();
  if (!root) return -1;
  cJSON *arr=cJSON_AddArrayToObject(root,"items");
  for (int i=0;i<n;i++) cJSON_AddItemToArray(arr,cJSON_CreateString(src));
  cJSON *copy=cJSON_Duplicate(root,1);
  cJSON_Delete(root);
  cJSON *items=cJSON_GetObjectItemCaseSensitive(copy,"items");
  int result=cJSON_GetArraySize(items);
  const char *s=cJSON_GetStringValue(cJSON_GetArrayItem(items,n/2));
  if (!s) return -2;
  for (; *s; ++s) result = (result * 31u + (unsigned char)*s) & 0x7fffffffu;
  cJSON_Delete(copy);
  return result;
}
C
cat > driver.c <<'C'
#include <stdio.h>
int probe(const char *,int);
int main(void) {
    char data[128];
    for (unsigned len=0; len<128; ++len) {
        for (unsigned j=0; j<len; ++j) data[j]=1+(len*37+j*11)%255;
        data[len]=0;
        int result=probe(data,1+len%20);
        if (result<0) return 1;
        printf("%d\n", result);
    }
    return ferror(stdout);
}
C
"$CLANG" -O2 -fuse-ld=mold tree.c cJSON.c driver.c -lm -o native
./native > answers
for unit in tree cJSON; do "$CLANG" -O2 -c -emit-llvm "$unit.c" -o "$unit.bc"; done
"$LLVM_LINK" tree.bc cJSON.bc -o joined.bc
"$LLVM_OPT" -passes=internalize,globaldce --internalize-public-api-list=probe -S joined.bc -o linked.ll
"$remelt" check linked.ll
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
cat >>probe.rs <<'RS'
fn compare(run: impl Fn(&str, &mut [u8], &[u64], u64) -> Result<u64, String>) {
    let mut answers = include_str!("answers").lines();
    for len in 0..128_u64 {
        let mut data: Vec<_> = (0..len).map(|j| (1+(len*37+j*11)%255) as u8).collect();
        data.push(0);
        let original = data.clone();
        let expected = answers.next().unwrap().parse().unwrap();
        assert_eq!(run("probe", &mut data, &[1+len%20], 5_000_000), Ok(expected), "length {len}");
        assert_eq!(data, original);
    }
    assert!(answers.next().is_none());
    println!("128 cJSON trees matched native C");
}
RS
rustc --edition=2024 -Dwarnings -C codegen-units=1 -C link-arg=-fuse-ld=mold "${args[@]}" probe.rs -o probe
./probe
