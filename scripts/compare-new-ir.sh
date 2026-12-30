#!/usr/bin/env bash
# Replay checked guest results against native objects from an LLVM 24 snapshot.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${LLC:=llc}" "${CLANG:=clang}"
cargo build --locked --offline --bin remelt
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp tests/new_ir/{fields,address}.ll "$tmp/"
cd "$tmp"
for source in fields address; do
    "$LLC" -filetype=obj "$source.ll" -o "$source.o"
done
cat >native.c <<'C'
#include <stdint.h>
#include <stdio.h>
uint32_t bits(uint32_t,uint8_t,uint32_t),safe(uint32_t,uint8_t,uint32_t),floats(uint32_t);
uint8_t extract(uint32_t,uint32_t);
uint64_t distance(char*,int);
int main(void) {
    char b[8193];
    for(int n=-4096;n<=4096;n++)
        printf("%llu\n",(unsigned long long)distance(b+4096,n));
    for(unsigned i=0;i<256;i++) {
        uint32_t x=i*0x9e3779b9u;
        printf("%u\n",floats(x));
        for(int k=0;k<=32;k++) {
            if(k<=24) printf("%u\n%u\n",bits(x,i^90,k),extract(x,k));
            printf("%u\n",safe(x,i^90,k));
        }
    }
}
C
"$CLANG" -O2 native.c fields.o address.o -fuse-ld=mold -o native
./native > expected
test "$(wc -l < expected)" -eq 29697
cat >driver.rs <<'RS'
#![forbid(unsafe_code)]
mod fields;
mod address;
fn main() {
    for n in -4096i32..=4096 {
        println!("{}",address::run("distance",&[0x100001000, n as u32 as u64],100).unwrap());
    }
    for i in 0..256u64 {
        let x=(i*0x9e3779b9)&0xffff_ffff;
        println!("{}",fields::run("floats",&[x],128).unwrap());
        for k in 0..=32 {
            if k<=24 {
                println!("{}",fields::run("bits",&[x,i^90,k],128).unwrap());
                println!("{}",fields::run("extract",&[x,k],128).unwrap());
            }
            println!("{}",fields::run("safe",&[x,i^90,k],128).unwrap());
        }
    }
}
RS
for pass in baseline optimized; do
    mkdir "$pass"
    cp driver.rs "$pass/"
    flags=()
    if [[ $pass == optimized ]]; then flags=(--opt); fi
    for source in fields address; do
        "$remelt" emit "$source.ll" "${flags[@]}" -o "$pass/$source.rs"
    done
    rustc --edition=2024 -C link-arg=-fuse-ld=mold "$pass/driver.rs" -o "$pass/driver"
    "$pass/driver" > actual
    cmp expected actual
    echo "$pass matched 29,697 native results"
done
