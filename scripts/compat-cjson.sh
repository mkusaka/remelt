#!/usr/bin/env bash
# Translate cJSON and the comparison client together, keeping all definitions.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${CLANG:=clang}" "${LLVM_LINK:=llvm-link}"
: "${CJSON_OPT:=2}"
case $CJSON_OPT in 0|1|2|3|s|z) ;; *) echo 'Invalid CJSON_OPT' >&2; exit 2;; esac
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
static unsigned fold(unsigned h, const char *s) {
    if (!s) return h;
    while (*s) h = h * 31u + (unsigned char)*s++;
    return h;
}
static unsigned digest(const cJSON *x, unsigned h) {
    for (; x; x=x->next) {
        h = fold(fold(h*31u+x->type,x->string),x->valuestring);
        h = h*31u + (unsigned)x->valueint;
        unsigned long long bits;
        __builtin_memcpy(&bits,&x->valuedouble,sizeof bits);
        h = h*31u + (unsigned)(bits>>32);
        h = h*31u + (unsigned)bits;
        if (x->child) h = digest(x->child,h);
        h = h*31u + 17;
    }
    return h;
}
int render(char *src, int cap) {
  cJSON *value=cJSON_ParseWithOpts(src,0,1);
  if (!value) return -1;
  char *out=cJSON_PrintUnformatted(value);
  cJSON_Delete(value);
  if (!out) return -2;
  int i=0;
  while(i<cap-1 && out[i]) { src[i]=out[i]; ++i; }
  int result=out[i] ? -3 : i;
  src[i]=0;
  cJSON_free(out);
  return result;
}
int probe(const char *src, int n) {
  if (n==-1) return (int)(fold(0,cJSON_Version())&0x7fffffffu);
  if (!n) {
    cJSON *value=cJSON_ParseWithOpts(src,0,1);
    if (!value) return -1;
    int result=digest(value,1)&0x7fffffffu;
    cJSON_Delete(value);
    return result;
  }
  cJSON *root=cJSON_CreateObject();
  if (!root) return -1;
  cJSON *arr=cJSON_AddArrayToObject(root,"items");
  for (int i=0;i<n;i++) cJSON_AddItemToArray(arr,cJSON_CreateString(src));
  cJSON *copy=cJSON_Duplicate(root,1);
  cJSON_Delete(root);
  cJSON *items=cJSON_GetObjectItem(copy,"ItEmS");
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
#include <string.h>
#include <stdlib.h>
int probe(const char *,int);
int render(char *,int);
static void printed(const char *s, int result) {
    char data[8192];
    strcpy(data,s);
    int n=render(data,sizeof data);
    if (result<0 ? n!=-1 : n<0) exit(7);
    putchar(':');
    for(int i=0;i<n;++i) printf("%02x",(unsigned char)data[i]);
    putchar('\n');
}
int main(int argc, char **argv) {
    printf("%d\n",probe("",-1));
    char data[128];
    for (unsigned len=0; len<128; ++len) {
        for (unsigned j=0; j<len; ++j) data[j]=1+(len*37+j*11)%255;
        data[len]=0;
        int result=probe(data,1+len%20);
        if (result<0) return 1;
        printf("%d\n", result);
    }
    const char *cases[] = {
        "null","true","false","0","-0","-12.34","1e9","-3.125E+4","2.5e-7",
        "[]","{}"," [ null, false, true, 0, -1.2, 1e+2 ] ",
        "{\"n\":123,\"child\":{\"a\":[1,2]}}","\"\\u3042\\uD83D\\uDE00\"",
        "\"\\t\\n\\r\\b\\f\\/\\\\\\\"\"","{\"key\":1,\"key\":2}",
        ""," ","[","[1,]","{\"k\":}","true false","[1e,2]","\"\\uD800\"",
        "\"\\uDC00\"","\"unterminated","{\"a\" 1}","[null}","[1] extra"
    };
    for (unsigned i=0;i<sizeof cases/sizeof *cases;++i) {
        int result=probe(cases[i],0);
        if ((result>=0)!=(i<16)) return 2;
        printf("%u ",(unsigned)result);
        for (const unsigned char *p=(const unsigned char *)cases[i];*p;++p) printf("%02x",*p);
        printed(cases[i],result);
    }
    if (argc!=12) return 3;
    for (int i=1;i<argc;++i) {
        FILE *in=fopen(argv[i],"rb");
        char buf[4097];
        if (!in) return 4;
        size_t n=fread(buf,1,sizeof buf,in);
        if (ferror(in) || n==sizeof buf || !n || fclose(in)) return 5;
        buf[n]=0;
        int result=probe(buf,0);
        if ((result<0)!=(i==6)) return 6;
        printf("%u ",(unsigned)result);
        for (size_t j=0;j<n;++j) printf("%02x",(unsigned char)buf[j]);
        printed(buf,result);
    }
    return ferror(stdout);
}
C
"$CLANG" "-O$CJSON_OPT" -fuse-ld=mold tree.c cJSON.c driver.c -lm -o native
./native tests/inputs/test{1..11} > answers
for unit in tree cJSON; do "$CLANG" "-O$CJSON_OPT" -c -emit-llvm "$unit.c" -o "$unit.bc"; done
"$LLVM_LINK" -S tree.bc cJSON.bc -o linked.ll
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
    let version = answers.next().unwrap().parse().unwrap();
    assert_eq!(run("probe",&mut [0],&[u32::MAX.into()],5_000_000),Ok(version));
    for len in 0..128_u64 {
        let mut data: Vec<_> = (0..len).map(|j| (1+(len*37+j*11)%255) as u8).collect();
        data.push(0);
        let original = data.clone();
        let expected = answers.next().unwrap().parse().unwrap();
        assert_eq!(run("probe", &mut data, &[1+len%20], 5_000_000), Ok(expected), "length {len}");
        assert_eq!(data, original);
    }
    let mut count=0;
    for row in answers {
        let (row,output)=row.split_once(':').unwrap();
        let (value,hex) = row.split_once(' ').unwrap();
        let mut data:Vec<_>=(0..hex.len()).step_by(2).map(|i|u8::from_str_radix(&hex[i..i+2],16).unwrap()).collect();
        data.push(0);
        let original=data.clone();
        let expected=value.parse::<u64>().unwrap();
        assert_eq!(run("probe",&mut data,&[0],5_000_000),Ok(expected),"parse case {count}: {hex}");
        assert_eq!(data,original);
        data.resize(8192,0xa5);
        let mut result=data.clone();
        let n=if expected==u32::MAX as u64 {
            assert!(output.is_empty());
            expected
        } else {
            let text:Vec<_>=(0..output.len()).step_by(2).map(|i|u8::from_str_radix(&output[i..i+2],16).unwrap()).collect();
            result[..text.len()].copy_from_slice(&text);
            result[text.len()]=0;
            text.len() as u64
        };
        assert_eq!(run("render",&mut data,&[8192],10_000_000),Ok(n),"render case {count}");
        assert!(data==result, "rendered bytes or guard changed in case {count}");
        count+=1;
    }
    assert_eq!(count,40);
    println!("128 cJSON trees and 40 parse and print cases matched native C");
}
RS
rustc --edition=2024 -Dwarnings -C codegen-units=16 -C link-arg=-fuse-ld=mold "${args[@]}" probe.rs -o probe
./probe
