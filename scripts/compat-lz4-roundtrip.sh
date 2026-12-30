#!/usr/bin/env bash
# Compare whole-module LZ4 compression and decompression with native C.
set -euo pipefail
cd "$(dirname "$0")/.."
revision=ebb370ca83af193212df4dcbadcc5d87bc0de2f0
if [[ -n ${LZ4_DIR:-} ]]; then LZ4_DIR=$(realpath "$LZ4_DIR"); fi
: "${CLANG:=clang}"
for tool in "$CLANG" mold rustc cargo sha256sum; do
    command -v "$tool" >/dev/null || { echo "Missing tool: $tool" >&2; exit 1; }
done
case ${LZ4_OPT:-s} in
    0|1|2|3|s|z) ;;
    *) echo "Invalid Clang optimization level" >&2; exit 2 ;;
esac
cargo build --offline --locked --quiet --bin remelt --lib
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
cat > manifest <<'DIGEST'
9396f7de527bc8435de9c7569fb7998e56545a84b4f3c2d808c0235c01774539  lz4.c
26b82efc53d1570f3b54eef02e9c4764c1ad374ff03cac04e2ced5ea4d4c552f  lz4.h
DIGEST
while read -r _ file; do
    if [[ -n ${LZ4_DIR:-} ]]; then
        cp "$LZ4_DIR/$file" "$file"
    else
        curl -fsSL --retry 2 --max-time 60 \
            "https://raw.githubusercontent.com/lz4/lz4/$revision/lib/$file" -o "$file"
    fi
done < manifest
sha256sum --check --status manifest || { echo 'LZ4 digest mismatch' >&2; exit 1; }

cat > oracle.c <<'C'
#include <stdio.h>
#include <string.h>
#include "lz4.h"
int main(void) {
    const int sizes[] = {0,1,4,7,11,12,13,15,16,17,31,32,63,64,255,256,511,1024,4096};
    char src[4096], packed[8192], dst[4096];
    for (int mode=0; mode<3; ++mode) {
        unsigned x = 43;
        for (int i=0; i<4096; ++i) {
            x = x * 1664525u + 1013904223u;
            src[i] = (char)(mode==0 ? 42 : mode==1 ? i%19 : x>>24);
        }
        for (size_t j=0; j<sizeof sizes / sizeof *sizes; ++j) {
            int n = sizes[j];
            int m = LZ4_compress_default(src, packed, n, sizeof packed);
            if (m<=0 || LZ4_decompress_safe(packed, dst, m, sizeof dst)!=n || memcmp(src,dst,n)) return 1;
            if (LZ4_decompress_safe(packed, dst, m, n)!=n || memcmp(src,dst,n)) return 2;
            int short_result = n ? LZ4_decompress_safe(packed, dst, m, n-1) : -1;
            if (short_result >= 0) return 3;
            printf("%d %d %d\n", n, m, short_result);
            fwrite(src,1,n,stdout);
            fwrite(packed,1,m,stdout);
        }
    }
    return ferror(stdout);
}
C
"$CLANG" -O2 -fuse-ld=mold oracle.c lz4.c -o native
./native > answers
case ${LZ4_VECTORIZE:-0} in
    0) flags=(-fno-vectorize -fno-slp-vectorize) ;;
    1) flags=() ;;
    *) echo "LZ4_VECTORIZE must be 0 or 1" >&2; exit 2 ;;
esac
"$CLANG" -O"${LZ4_OPT:-s}" "${flags[@]}" -S -emit-llvm lz4.c -o module.ll
"$remelt" check module.ll
"$remelt" emit module.ll -o whole.rs
case ${1:-} in
    --whole) mv whole.rs generated.rs ;;
    --interpret)
        cat > generated.rs <<'RS'
#![forbid(unsafe_code)]
fn main() {
    let input = std::fs::read_to_string("module.ll").unwrap();
    let mut module = remelt::parser::parse(&input).unwrap();
    exercise(&module);
    remelt::opt::promote(&mut module);
    remelt::opt::narrow_unsigned(&mut module);
    remelt::opt::fold(&mut module);
    exercise(&module);
}
use remelt::interpreter::RegionArg;
fn exercise(module: &remelt::Module) {
    compare(|name, buf, args, fuel| {
        remelt::interpreter::run_with_region(module, name, buf, args, fuel)
    });
}
RS
        ;;
    "")
        "${LLVM_OPT:-opt}" -S -passes=internalize,globaldce \
            -internalize-public-api-list=LZ4_compress_default,LZ4_decompress_safe module.ll -o reachable.ll
        "$remelt" emit reachable.ll -o generated.rs
        ;;
    *) echo "Use --whole, --interpret or no arguments" >&2; exit 2 ;;
esac
if [[ ${1:-} != --interpret ]]; then
    echo 'fn main() { compare(run_with_region); }' >> generated.rs
fi
cat >> generated.rs <<'RS'
fn compare(run_with_region: impl Fn(&str,&mut [u8],&[RegionArg],u64)->Result<u64,String>) {
    use std::io::{BufRead, Read};
    use RegionArg::{Offset, Scalar};
    let mut input = std::io::BufReader::new(std::fs::File::open("answers").unwrap());
    let mut count = 0;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).unwrap()==0 {break}
        let mut fields = line.split_whitespace();
        let n = fields.next().unwrap();
        let m = fields.next().unwrap();
        let short: i32 = fields.next().unwrap().parse().unwrap();
        assert!(fields.next().is_none());
        let n:usize = n.parse().unwrap();
        let m:usize = m.parse().unwrap();
        let mut src = vec![0;n];
        let mut packed = vec![0;m];
        input.read_exact(&mut src).unwrap();
        input.read_exact(&mut packed).unwrap();
        let mut data = vec![0xa5;16512];
        data[64..64+n].copy_from_slice(&src);
        let c = run_with_region(
            "LZ4_compress_default", &mut data,
            &[Offset(64), Offset(4160), Scalar(n as u64), Scalar(8192)], 10_000_000,
        );
        assert_eq!(c, Ok(m as u64), "compression case {count}, {n} bytes");
        assert_eq!(&data[4160..4160+m], &packed, "packed case {count}");
        assert_eq!(&data[64..64+n], &src);
        let d = run_with_region(
            "LZ4_decompress_safe", &mut data,
            &[Offset(4160), Offset(12352), Scalar(m as u64), Scalar(4096)], 10_000_000,
        );
        assert_eq!(d, Ok(n as u64), "decode case {count}, {n} bytes");
        assert_eq!(&data[12352..12352+n], &src, "output case {count}");
        // A fresh destination catches missing writes and stores past the declared capacity.
        for capacity in [n, n.saturating_sub(1)] {
            data[12352..].fill(0xa5);
            let before = data[..12352].to_vec();
            let value = run_with_region(
                "LZ4_decompress_safe", &mut data,
                &[Offset(4160), Offset(12352), Scalar(m as u64), Scalar(capacity as u64)],
                10_000_000,
            ).unwrap() as i32;
            assert_eq!(value, if capacity == n { n as i32 } else { short },
                       "decode case {count}, capacity {capacity}");
            assert_eq!(&data[..12352], before.as_slice());
            assert!(data[12352+capacity..].iter().all(|&b| b == 0xa5));
            if capacity == n {
                assert_eq!(&data[12352..12352+n], &src);
            }
            if n == 0 { break; }
        }
        count+=1;
    }
    assert_eq!(count,57);
    println!("{count} native and Remelt LZ4 round trips matched");
}
RS
args=()
if [[ ${1:-} == --interpret ]]; then args+=(--extern "remelt=$library"); fi
rustc --edition=2024 -C link-arg=-fuse-ld=mold -Dwarnings "${args[@]}" generated.rs -o check
./check

# The normal compression path need not trigger the dictionary reset loop.
if [[ ${LZ4_VECTORIZE:-0} == 1 && ${LZ4_OPT:-s} == s ]]; then
    "${LLVM_EXTRACT:-llvm-extract}" --func=LZ4_renormDictT -S module.ll -o renorm.ll
    grep -q '@llvm.usub.sat.v4i32' renorm.ll
    "$remelt" emit renorm.ll -o renorm.rs
    cat >> renorm.rs <<'RS'
fn main() {
    let mut data = vec![0;16416];
    let current = 0x8000_0000u32;
    data[16400..16404].copy_from_slice(&current.to_le_bytes());
    for (i,lane) in data[..16384].chunks_exact_mut(4).enumerate() {
        lane.copy_from_slice(&(current - 65536 + i as u32 - 2048).to_le_bytes());
    }
    run_with_buffer("LZ4_renormDictT",&mut data,&[1],1000000).unwrap();
    for (i,lane) in data[..16384].chunks_exact(4).enumerate() {
        assert_eq!(lane,(i as u32).saturating_sub(2048).to_le_bytes());
    }
    assert_eq!(data[16400..16404],65536u32.to_le_bytes());
    println!("4096 saturated lanes matched");
}
RS
    rustc --edition=2024 -Dwarnings -C link-arg=-fuse-ld=mold renorm.rs -o renorm
    ./renorm
fi
