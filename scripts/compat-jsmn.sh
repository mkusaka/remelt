#!/usr/bin/env bash
# Replay the native upstream test suite's parser calls with generated Rust.
set -euo pipefail
cd "$(dirname "$0")/.."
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
cargo build --quiet --offline --locked --bin remelt
bin=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
cd "$work"
sha256sum --check --status <<'HASH'
c04533e9181e1e33baceb0f55ac449b05145bb936e8c68cc77dfe0d8277514fb  jsmn.h
8896660fde7631bd514c431a06807a048c9ea37ad60548d70e32f76831e7ed1e  test/test.h
189ed2b1f1077f63c8e73bcce28bc2c8625c5db814f6637a7c18fc3ac1a78f7b  test/tests.c
81c2e4a9ca467eed450a5b7845f874d0d1e59b4c363f5520625f9e62ee5f588a  test/testutil.h
HASH
cat > wrapper.c <<'C'
#include "jsmn.h"
int probe(unsigned char *buf, unsigned n, unsigned count, int present) {
    return jsmn_parse((jsmn_parser *)buf, (const char *)buf + 12, n,
                      present ? (jsmntok_t *)(buf + 12 + ((n+3)&~3u)) : NULL, count);
}
C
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
cat > driver.rs <<'RS'
#![forbid(unsafe_code)]
mod generated;
fn word(s: &mut &[u8]) -> u32 {
    let (a,b) = s.split_at(4); *s = b; u32::from_le_bytes(a.try_into().unwrap())
}
fn main() {
    let data = std::fs::read("calls").unwrap();
    let mut s = data.as_slice();
    let mut cases = 0;
    while !s.is_empty() {
        let n = word(&mut s) as usize;
        let count = word(&mut s);
        let present = word(&mut s);
        let bytes = word(&mut s) as usize;
        let offset = 12 + n.next_multiple_of(4);
        let mut buf = vec![0; offset + bytes];
        buf[12..12+n].copy_from_slice(&s[..n]);
        s = &s[n..];
        buf[..12].copy_from_slice(&s[..12]);
        buf[offset..].copy_from_slice(&s[12..12+bytes]);
        s = &s[12+bytes..];
        let result = word(&mut s);
        let mut expected = buf.clone();
        expected[..12].copy_from_slice(&s[..12]);
        expected[offset..].copy_from_slice(&s[12..12+bytes]);
        s = &s[12+bytes..];
        let args = [n as u64, count.into(), present.into()];
        let got = generated::run_with_buffer("probe",&mut buf,&args,5_000_000).unwrap();
        assert_eq!(got,u64::from(result),"return at call {cases}");
        assert_eq!(buf,expected,"state at call {cases}");
        cases += 1;
    }
    assert!(cases > 50);
    println!("{cases} native parser calls matched");
}
RS
for mode in default strict links both; do
    flags=()
    if [[ $mode == strict || $mode == both ]]; then flags+=(-DJSMN_STRICT=1); fi
    if [[ $mode == links || $mode == both ]]; then flags+=(-DJSMN_PARENT_LINKS=1); fi
    echo "$mode"
    clang -O2 -ftrivial-auto-var-init=zero -fuse-ld=mold "${flags[@]}" native.c -o native
    ./native 2> calls
    for level in 0 s; do
        clang -O"$level" -S -emit-llvm "${flags[@]}" wrapper.c -o parser.ll
        rm -f generated.rs
        "$bin" emit parser.ll --opt -o generated.rs
        rustc --edition=2024 -C link-arg=-fuse-ld=mold -Dwarnings driver.rs
        ./driver
    done
done
