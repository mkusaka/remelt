#!/usr/bin/env bash
# Compare unmodified, linked zlib IR with native compression and expansion.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${CLANG:=clang}"
: "${LLVM_LINK:=llvm-link}"
case ${1:-} in --interpret|--whole|--opt) ;; *) echo 'Use --interpret, --whole or --opt' >&2; exit 2;; esac
: "${ZLIB_OPT:=2}"
case $ZLIB_OPT in 0|1|2|3|s|z) ;; *) echo 'Invalid ZLIB_OPT' >&2; exit 2;; esac
source scripts/zlib-source.sh
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
extract_zlib_source
cd zlib-1.3.1
units=(compress uncompr deflate trees inflate inftrees inffast adler32 crc32 zutil)
for src in "${units[@]}"; do
    "$CLANG" "-O$ZLIB_OPT" -emit-llvm -c "$src.c" -o "$src.bc"
done
"$LLVM_LINK" -S "${units[@]/%/.bc}" -o linked.ll
"$remelt" check linked.ll
cat > oracle.c <<'C'
#include "zlib.h"
#include <stdio.h>
#include <string.h>
int main(void) {
    unsigned char src[4096], packed[8192], out[4096];
    const unsigned sizes[] = {0,1,7,33,257,4096};
    const int levels[] = {0,1,6,9};
    for (unsigned mode=0; mode<3; ++mode) {
        unsigned seed=73;
        for (unsigned i=0;i<sizeof src;++i) {
            seed=seed*1664525u+1013904223u;
            src[i]=mode==0?7:mode==1?i%23:seed>>24;
        }
        for (unsigned j=0; j<sizeof sizes/sizeof *sizes; ++j) {
            for (unsigned k=0; k<sizeof levels/sizeof *levels; ++k) {
                unsigned long n=sizes[j], m=sizeof packed, cap=sizeof out;
                int level=levels[k];
                if (compress2(packed,&m,src,n,level)!=Z_OK) return 1;
                if (uncompress(out,&cap,packed,m)!=Z_OK || cap!=n || memcmp(out,src,n)) return 2;
                printf("%lu %lu %d\n",n,m,level);
                fwrite(src,1,n,stdout);
                fwrite(packed,1,m,stdout);
            }
        }
    }
    return ferror(stdout);
}
C
"$CLANG" "-O$ZLIB_OPT" -fuse-ld=mold oracle.c "${units[@]/%/.c}" -o native
./native > answers
args=()
if [[ $1 == --interpret ]]; then
    args=(--extern "remelt=$library")
    cat > probe.rs <<'RS'
#![forbid(unsafe_code)]
use remelt::interpreter::RegionArg;
fn main() {
    let mut m = remelt::parser::parse(&std::fs::read_to_string("linked.ll").unwrap()).unwrap();
    assert!(remelt::opt::zero_malloc(&mut m)>0);
    for optimized in [false,true] {
        if optimized {
            remelt::opt::promote(&mut m);
            remelt::opt::narrow_unsigned(&mut m);
            remelt::opt::fold(&mut m);
        }
        compare(|name,data,args,fuel| remelt::interpreter::run_with_region(&m,name,data,args,fuel));
    }
}
RS
else
    if [[ $1 == --opt ]]; then args=(--opt); fi
    "$remelt" emit linked.ll --zero-malloc "${args[@]}" -o probe.rs
    echo 'fn main() {compare(run_with_region);}' >> probe.rs
    args=()
fi
cat >>probe.rs <<'RS'
fn compare(run: impl Fn(&str,&mut [u8],&[RegionArg],u64)->Result<u64,String>) {
    use std::io::{BufRead, Read};
    use RegionArg::{Offset,Scalar};
    let mut input=std::io::BufReader::new(std::fs::File::open("answers").unwrap());
    for record in 0..72 {
        let mut line=String::new();
        input.read_line(&mut line).unwrap();
        let fields:Vec<usize>=line.split_whitespace().map(|s|s.parse().unwrap()).collect();
        let [n,m,level]=fields[..] else {panic!("bad record")};
        let mut src=vec![0;n];
        let mut packed=vec![0;m];
        input.read_exact(&mut src).unwrap();
        input.read_exact(&mut packed).unwrap();
        for (func,source,expected,capacity) in [
            ("compress2",&src,&packed,8192u64),
            ("uncompress",&packed,&src,4096u64),
        ] {
            let mut data=vec![0xa5u8;16416];
            data[..8].copy_from_slice(&capacity.to_le_bytes());
            data[16..16+source.len()].copy_from_slice(source);
            let mut params=vec![Offset(8208),Offset(0),Offset(16),Scalar(source.len() as u64)];
            if func=="compress2" {params.push(Scalar(level as u64));}
            let result=run(func,&mut data,&params,250_000_000);
            assert_eq!(result,Ok(0),"{func} record {record}, level {level}, n={n}");
            assert_eq!(u64::from_le_bytes(data[..8].try_into().unwrap()),expected.len() as u64);
            assert_eq!(&data[8208..8208+expected.len()],expected,"{func} record {record}");
            assert_eq!(&data[16..16+source.len()],source);
            assert_eq!(&data[8..16],&[0xa5;8]);
            assert_eq!(&data[16400..],&[0xa5;16]);
        }
    }
    assert!(input.fill_buf().unwrap().is_empty());
    println!("72 compression and 72 expansion records matched");
}
RS
rustc --edition=2024 -Dwarnings -C link-arg=-fuse-ld=mold "${args[@]}" probe.rs -o probe
./probe
