#!/usr/bin/env bash
# Replay checked guest results against native objects from an LLVM 24 snapshot.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${LLC:=llc}" "${CLANG:=clang}"
cargo build --locked --offline --bin remelt
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp tests/new_ir/{fields,address,products}.ll "$tmp/"
cd "$tmp"
for source in fields address products; do
    "$LLC" -filetype=obj "$source.ll" -o "$source.o"
done
cat >native.c <<'C'
#include <stdint.h>
#include <stdio.h>
uint32_t choose(uint32_t,uint32_t),bits(uint32_t,uint8_t,uint32_t),safe(uint32_t,uint8_t,uint32_t),floats(uint32_t);
uint8_t extract(uint32_t,uint32_t);
uint64_t distance(char*,int);
uint64_t signed_high(uint64_t,uint64_t),unsigned_high(uint64_t,uint64_t);
uint64_t signed_pair(uint64_t,uint64_t),unsigned_pair(uint64_t,uint64_t);
int main(void) {
    for (uint64_t i=0;i<4096;i++) {
        uint64_t x=i*UINT64_C(0x9e3779b97f4a7c15), y=~(i*UINT64_C(0xd1342543de82ef95));
        printf("%llu\n%llu\n%llu\n%llu\n",
               (unsigned long long)signed_high(x,y),(unsigned long long)unsigned_high(x,y),
               (unsigned long long)signed_pair(x,y),(unsigned long long)unsigned_pair(x,y));
    }
    char b[8193];
    for(int n=-4096;n<=4096;n++)
        printf("%llu\n",(unsigned long long)distance(b+4096,n));
    for(unsigned i=0;i<256;i++) {
        uint32_t x=i*0x9e3779b9u;
        printf("%u\n%u\n",choose(x,x),choose(x,~x));
        printf("%u\n",floats(x));
        for(int k=0;k<=32;k++) {
            if(k<=24) printf("%u\n%u\n",bits(x,i^90,k),extract(x,k));
            printf("%u\n",safe(x,i^90,k));
        }
    }
}
C
"$CLANG" -O2 native.c fields.o address.o products.o -fuse-ld=mold -o native
./native > expected
test "$(wc -l < expected)" -eq 46593
cat >driver.rs <<'RS'
#![forbid(unsafe_code)]
mod fields;
mod address;
mod products;
fn main() {
    for i in 0..4096u64 {
        let x=i.wrapping_mul(0x9e3779b97f4a7c15);
        let y=!i.wrapping_mul(0xd1342543de82ef95);
        for name in ["signed_high","unsigned_high","signed_pair","unsigned_pair"] {
            println!("{}",products::run(name,&[x,y],128).unwrap());
        }
    }
    for n in -4096i32..=4096 {
        println!("{}",address::run("distance",&[0x100001000, n as u32 as u64],100).unwrap());
    }
    for i in 0..256u64 {
        let x=(i*0x9e3779b9)&0xffff_ffff;
        for y in [x, x^0xffff_ffff] {
            println!("{}",fields::run("choose",&[x,y],128).unwrap());
        }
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
    for source in fields address products; do
        "$remelt" emit "$source.ll" "${flags[@]}" -o "$pass/$source.rs"
    done
    rustc --edition=2024 -C link-arg=-fuse-ld=mold "$pass/driver.rs" -o "$pass/driver"
    "$pass/driver" > actual
    cmp expected actual
    echo "$pass matched 46,593 native results"
done
