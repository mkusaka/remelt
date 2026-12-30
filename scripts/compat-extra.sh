#!/usr/bin/env bash
# Compare musl's byte comparison routine against generated buffer entry points.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/reuse-compat-rust.sh
region_script=$(realpath scripts/compat-regions.sh)
if [[ -n ${MUSL_STRNCMP_SOURCE:-} ]]; then
    export MUSL_STRNCMP_SOURCE
    MUSL_STRNCMP_SOURCE=$(realpath "$MUSL_STRNCMP_SOURCE")
fi
revision=0784374d561435f7c787a555aeab8ede699ed298
sha=826b1b5e84d3c0fb68be827c051f6dc0d67da17ee3a444e94be0e5360586916f
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
if [[ -n ${MUSL_MEMCMP_SOURCE:-} ]]; then
    cp "$MUSL_MEMCMP_SOURCE" "$work/memcmp.c"
else
    curl -fsSL --max-time 60 --retry 2 \
        "https://raw.githubusercontent.com/ifduyue/musl/$revision/src/string/memcmp.c" -o "$work/memcmp.c"
fi
printf '%s  %s\n' "$sha" "$work/memcmp.c" | sha256sum --check --status
cargo build --quiet --locked --bin remelt
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
cd "$work"
cat > case.c <<'C'
#include "memcmp.c"
int compare(unsigned char *data, size_t n) {
    return memcmp(data, data+n, n);
}
C
cat > native.c <<'C'
#include <stdio.h>
int compare(unsigned char *, size_t);
static void record(unsigned char *data, size_t n) {
    printf("%d",compare(data,n));
    for (size_t i=0; i<2*n; ++i) printf(" %u",(unsigned)data[i]);
    putchar('\n');
}
int main(void) {
    unsigned char data[128] = {0};
    for (unsigned a=0; a<256; ++a)
        for (unsigned b=0; b<256; ++b) {
            data[0] = a;
            data[1] = b;
            record(data,1);
        }
    for (size_t n=0; n<=64; ++n) {
        for (size_t i=0; i<n; ++i) data[i]=data[n+i]=(unsigned char)(i*97+n);
        record(data,n);
        for (size_t j=0; j<n; ++j) {
            unsigned char saved=data[j];
            data[j]=0;
            data[n+j]=255;
            record(data,n);
            data[j]=255;
            data[n+j]=0;
            record(data,n);
            data[j]=data[n+j]=saved;
        }
    }
}
C
clang -O2 -fno-builtin -fuse-ld=mold case.c native.c -o native
./native > answers
cat > check.rs <<'RS'
#![forbid(unsafe_code)]
type Entry=fn(&str,&mut [u8],&[u64],u64)->Result<u64,String>;
fn main(){
    let text=std::fs::read_to_string("answers").unwrap();
    let cases:Vec<_>=text.lines().map(|line|{
        let mut fields=line.split_whitespace();
        let expected=fields.next().unwrap().parse::<i32>().unwrap();
        let data:Vec<u8>=fields.map(|s|s.parse().unwrap()).collect();
        (data,expected)
    }).collect();
    assert_eq!(cases.len(),69761);
    for &(label,entry) in CHECKS {
        let start=std::time::Instant::now();
        let mut buffer=Vec::with_capacity(128);
        for (i,(data,expected)) in cases.iter().enumerate(){
            buffer.clone_from(data);
            let result=entry("compare",&mut buffer,&[(data.len()/2) as u64],20000).unwrap();
            assert_eq!(result as i32,*expected,"{label} row {i}");
            assert_eq!(&buffer,data,"{label} mutated row {i}");
        }
        println!("{label} passed {} cases in {} us",cases.len(),start.elapsed().as_micros());
    }
}
RS
for level in 0 1 2 3 s z; do
    clang "-O$level" -fno-builtin -S -emit-llvm case.c -o input.ll
    for mode in default optimized; do
        flags=()
        if [[ $mode == optimized ]]; then flags+=(--opt); fi
        id="level_${level}_$mode"
        "$remelt" emit input.ll "${flags[@]}" -o "$id.rs"
        declare_compat_module "$id" >> check.rs
        printf '("-O%s %s", %s::run_with_buffer),\n' "$level" "$mode" "$id" >> list
        printf 'musl memcmp -O%s %s %s source bytes\n' "$level" "$mode" "$(wc -c < "$id.rs")"
    done
done
echo 'const CHECKS:&[(&str,Entry)]=&[' >> check.rs
cat list >> check.rs
echo '];' >> check.rs
rustc --edition=2024 -Dwarnings -O -C link-arg=-fuse-ld=mold check.rs -o check
./check

# Reuse the verified source for an independent, adapter-free C caller.
REMELT="$remelt" MUSL_MEMCMP_SOURCE="$work/memcmp.c" bash "$region_script"
