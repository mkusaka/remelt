#!/usr/bin/env bash
# Compare UTF-8 validation, repair and UTF-16/32 conversions with utfcpp.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/compare-guest.sh
: "${CLANGXX:=clang++}" "${UTFCPP_OPT:=2}"
case ${1:-} in
    --all) modes=(--interpret --whole --opt);;
    --interpret|--whole|--opt) modes=("$1");;
    *) echo 'Use --all, --interpret, --whole or --opt' >&2; exit 2;;
esac
case $UTFCPP_OPT in 0|1|2|3|s|z) ;; *) echo 'Invalid UTFCPP_OPT' >&2; exit 2;; esac
if [[ -n ${UTFCPP_ARCHIVE:-} ]]; then UTFCPP_ARCHIVE=$(realpath "$UTFCPP_ARCHIVE"); fi
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
if [[ -n ${UTFCPP_ARCHIVE:-} ]]; then
    cp "$UTFCPP_ARCHIVE" source.tar.gz
else
    curl -fsSL --retry 2 --max-time 60 \
        https://codeload.github.com/nemtrif/utfcpp/tar.gz/refs/tags/v4.0.6 -o source.tar.gz
fi
echo '6920a6a5d6a04b9a89b2a89af7132f8acefd46e0c2a7b190350539e9213816c0  source.tar.gz' | sha256sum -c --status
tar -xzf source.tar.gz utfcpp-4.0.6/source
cat >client.cpp <<'CPP'
#include <utf8/unchecked.h>
#include <cstring>

// Each source byte yields at most one scalar and at most one UTF-16
// unit on average. Replacing one invalid byte can write three bytes.
extern "C" unsigned probe(unsigned char* p, unsigned n) {
    if (n>24) return ~0u;
    auto end=p+n;
    unsigned first=utf8::find_invalid(p,end)-p;
    bool valid=utf8::is_valid(p,end);
    bool bom=utf8::starts_with_bom(p,end);
    auto clean=p+24;
#ifdef LOCAL_STATIC
    auto last=utf8::unchecked::replace_invalid(p,end,clean);
#else
    auto last=utf8::unchecked::replace_invalid(p,end,clean,char32_t(0xfffd));
#endif
    char16_t words[24];
    char32_t codes[24];
    auto w=utf8::unchecked::utf8to16(clean,last,words);
    auto c=utf8::unchecked::utf8to32(clean,last,codes);
    std::memcpy(p+96,words,(w-words)*sizeof(*words));
    std::memcpy(p+144,codes,(c-codes)*sizeof(*codes));
    utf8::unchecked::utf16to8(words,w,p+240);
    utf8::unchecked::utf32to8(codes,c,p+312);
    return first | (valid<<5) | (bom<<6) | (unsigned(last-clean)<<7)
                 | (unsigned(w-words)<<14) | (unsigned(c-codes)<<19);
}
CPP
cat >native.cpp <<'CPP'
#include <cstdio>
#include <cstring>
extern "C" unsigned probe(unsigned char*,unsigned);
int main() {
    static_assert(sizeof(unsigned)==4);
    unsigned char row[25], p[384];
    for (int i=0;i<1024;i++) {
        if (std::fread(row,1,sizeof(row),stdin)!=sizeof(row)) return 1;
        std::memset(p,0xa5,sizeof(p));
        std::memcpy(p,row+1,24);
        unsigned result=probe(p,row[0]);
        if (std::fwrite(&result,1,4,stdout)!=4 ||
            std::fwrite(p,1,sizeof(p),stdout)!=sizeof(p)) return 2;
    }
}
CPP
cat >cases.py <<'PY'
from pathlib import Path

samples = [bytes([b]) for b in range(256)]
samples += [bytes([0, b, 0x80, 0x80, 0x80, 0x61]) for b in range(256)]
samples += [bytes.fromhex(text) for text in (
    "", "efbbbf", "efbbbf0041", "41efbbbf", "00ef", "efbb", "00007f", "c280",
    "dfbf", "e0a080", "ed9fbf", "ee8080", "efbfbf", "f0908080", "f48fbfbf", "f4908080",
    "c080", "c1bf", "e09fbf", "eda080", "edbfbf", "f08fbfbf", "e282", "f09f92",
    "c241", "e28241", "f09f9241", "808080", "f5808080", "ff"*24, "00"*24, "f09f9880"*6,
)]
state = 42
def draw():
    global state
    state = (1664525 * state + 1013904223) & 0xffffffff
    return state >> 8

for i in range(240):
    points = [draw() % limit for limit in (128, 2048, 65536, 0x110000, 0x110000, 0x110000)]
    samples.append("".join(chr(c) for c in points if not 0xd800 <= c <= 0xdfff).encode())
    samples.append(bytes(draw() & 255 for _ in range(i % 23 + 2)))
assert len(set(samples)) == len(samples) == 1024 and all(len(s) <= 24 for s in samples)
Path("cases").write_bytes(b"".join(bytes([len(s)]) + s.ljust(24, b"\xa5") for s in samples))
PY
cat >compare.rs <<'RS'
fn compare(run: impl Fn(&str, &mut [u8], &[u64], u64) -> Result<u64,String>) {
    let cases = std::fs::read("cases").unwrap();
    let answers = std::fs::read("answers").unwrap();
    assert_eq!((cases.len(),answers.len()),(1024*25,1024*388));
    for (i,(input,answer)) in cases.chunks_exact(25).zip(answers.chunks_exact(388)).enumerate() {
        let n=usize::from(input[0]);
        let bytes=&input[1..1+n];
        let mut p=[0xa5;384];
        p[..24].copy_from_slice(&input[1..]);
        let bits=u32::from_le_bytes(answer[..4].try_into().unwrap());
        assert_eq!(run("probe",&mut p,&[n as u64],500_000),Ok(u64::from(bits)),"case {i}");
        assert_eq!(&p,&answer[4..],"case {i}");
        assert_eq!(&p[..24],&input[1..]);
        let valid=std::str::from_utf8(bytes);
        let first=valid.map_or_else(|e|e.valid_up_to(), |_|n);
        let clean=std::str::from_utf8(&p[24..24+((bits as usize>>7)&127)]).unwrap();
        if let Ok(original)=valid { assert_eq!(original,clean); }
        let words:Vec<_>=clean.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let codes:Vec<_>=clean.chars().flat_map(|c|(c as u32).to_le_bytes()).collect();
        let expected=first | ((first==n) as usize)<<5 | (bytes.starts_with(&[239,187,191]) as usize)<<6
            | clean.len()<<7 | (words.len()/2)<<14 | (codes.len()/4)<<19;
        assert_eq!(bits as usize,expected);
        for (offset,limit,data) in [(24,96,clean.as_bytes()),(96,144,&words),(144,240,&codes),
                                     (240,312,clean.as_bytes()),(312,384,clean.as_bytes())] {
            assert!(offset+data.len()<=limit);
            assert_eq!(&p[offset..offset+data.len()],data);
            assert!(p[offset+data.len()..limit].iter().all(|&b| b==0xa5));
        }
    }
    println!("1024 UTF-8 cases matched native utfcpp");
}
RS
flags=(-std=c++17 "-O$UTFCPP_OPT" -Iutfcpp-4.0.6/source)
python3 cases.py
repairs=(explicit)
if [[ $UTFCPP_OPT != 0 ]]; then repairs+=(default); fi
for repair in "${repairs[@]}"; do
    echo "Testing $repair replacement"
    if [[ $repair == default ]]; then flags+=(-DLOCAL_STATIC); fi
    "$CLANGXX" "${flags[@]}" -fuse-ld=mold client.cpp native.cpp -o native
    ./native <cases >answers
    "$CLANGXX" "${flags[@]}" -S -emit-llvm client.cpp -o linked.ll
    if [[ $repair == default ]]; then
        grep -q 'call i32 @__cxa_guard_acquire(' linked.ll
        grep -q 'call void @__cxa_guard_release(' linked.ll
        cmp explicit.answers answers
    else
        cp answers explicit.answers
    fi
    run_comparisons
    rm -f probewhole.rs probeopt.rs probeinterpret.rs
done
