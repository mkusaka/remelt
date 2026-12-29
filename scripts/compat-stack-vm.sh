#!/usr/bin/env bash
# Run real bytecode through the complete upstream vm_exec loop and native C.
set -euo pipefail
cd "$(dirname "$0")/.."
revision=6d871bd299a31f83ddc1150e8941e9b03405c817
if [[ -n ${STACK_VM_SRC:-} ]]; then STACK_VM_SRC=$(realpath "$STACK_VM_SRC"); fi
if [[ -z ${REMELT:-} ]]; then
    cargo build --offline --locked --quiet --bin remelt
    REMELT="${CARGO_TARGET_DIR:-target}/debug/remelt"
fi
compiler=$(realpath "$REMELT")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
cat > manifest <<'SHA'
3d5e5fc626ae15b35104d6ba9cda85cdd53c9d95b720cdaea92b6e9e05c856e1  vm.c
532be31c121124f9a2404c0be9c56907c3bb086d085016f5d8c56720cce0ddca  vm.h
SHA
while read -r _ file; do
    if [[ -n ${STACK_VM_SRC:-} ]]; then
        cp "$STACK_VM_SRC/$file" "$file"
    else
        curl -fsSL --retry 2 --max-time 60 \
            "https://raw.githubusercontent.com/parrt/simple-virtual-machine-C/$revision/src/$file" -o "$file"
    fi
done < manifest
sha256sum --check --status manifest || { echo 'VM digest mismatch' >&2; exit 1; }

cat > bridge.c <<'C'
#include <stdbool.h>
#include "vm.h"
int probe(int *code, int len, int arg) {
    VM vm;
    int globals[2]={arg,0};
    vm.code=code;
    vm.code_size=len;
    vm.globals=globals;
    vm.nglobals=2;
    vm_exec(&vm,0,false);
    return globals[1];
}
C
cat > oracle.c <<'C'
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include "vm.h"
int probe(int *, int, int);
static void sample(int *code, int len, int n, int answer) {
    int observed=probe(code,len,n);
    if (observed!=answer) abort();
    printf("%d %d",n,observed);
    for (int i=0;i<len;++i) printf(" %d",code[i]);
    puts("");
}
#define SAMPLE(program,n,value) sample(program,sizeof(program)/sizeof(int),n,value)
int main(void) {
    int affine[]={GLOAD,0,ICONST,5,IMUL,ICONST,11,IADD,GSTORE,1,HALT};
    int sum[]={GLOAD,0,ICONST,1,ILT,BRT,23,GLOAD,1,GLOAD,0,IADD,GSTORE,1,
               GLOAD,0,ICONST,1,ISUB,GSTORE,0,BR,0,HALT};
    int square[]={GLOAD,0,CALL,9,1,1,GSTORE,1,HALT,
                  LOAD,0,LOAD,0,IMUL,STORE,1,LOAD,1,RET};
    int factorial[]={GLOAD,0,CALL,9,1,0,GSTORE,1,HALT,
                     LOAD,0,ICONST,2,ILT,BRF,19,ICONST,1,RET,
                     LOAD,0,LOAD,0,ICONST,1,ISUB,CALL,9,1,0,IMUL,RET};
    int equal[]={ICONST,123,POP,GLOAD,0,ICONST,7,IEQ,GSTORE,1,HALT};
    for(int n=-128;n<=128;++n) {
        SAMPLE(affine,n,5*n+11);
        SAMPLE(square,n,n*n);
        SAMPLE(equal,n,n==7);
    }
    for(int n=0;n<=128;++n) SAMPLE(sum,n,n*(n+1)/2);
    int product=1;
    for(int n=0;n<=12;++n) {
        if(n) product*=n;
        SAMPLE(factorial,n,product);
    }
}
C
clang -O2 -fuse-ld=mold vm.c bridge.c oracle.c -o native
./native > expected

# Provide a silent host for diagnostic services. The corpus never prints
# and never enters the invalid-opcode path, which cannot return.
cat > host.c <<'C'
#include <stdio.h>
int host_print(const char *format, ...) { return 0; }
int host_error(FILE *file, const char *format, ...) { return 0; }
void host_stop(int status) { for (;;) {} }
C
for src in vm bridge host; do
    clang -O1 -fno-vectorize -fno-slp-vectorize -fno-builtin -emit-llvm -c \
        -Dprintf=host_print -Dfprintf=host_error -Dexit=host_stop "$src.c" -o "$src.bc"
done
llvm-link vm.bc bridge.bc host.bc -o linked.bc
opt -S -passes='internalize,globaldce,default<O1>' \
    -internalize-public-api-list=probe linked.bc -o interpreter.ll
llvm-as interpreter.ll -o /dev/null
grep -q 'switch i32' interpreter.ll
"$compiler" emit interpreter.ll -o plain.rs
"$compiler" emit interpreter.ll --opt -o optimized.rs
cat > check.rs <<'RS'
#![forbid(unsafe_code)]
mod plain;
mod optimized;
type Run = fn(&str, &mut [u8], &[u64], u64) -> Result<u64, String>;
fn check(run: Run, label: &str) {
    let cases = std::fs::read_to_string("expected").unwrap();
    assert_eq!(cases.lines().count(),913);
    for (id, line) in cases.lines().enumerate() {
        let mut values=line.split_whitespace().map(|s| s.parse::<i32>().unwrap());
        let input=values.next().unwrap() as u32;
        let expected=values.next().unwrap() as u32;
        let original:Vec<u8>=values.flat_map(i32::to_le_bytes).collect();
        let args=[(original.len()/4) as u64, u64::from(input)];
        let mut code=original.clone();
        assert_eq!(run("probe", &mut code, &args, 2_000_000), Ok(u64::from(expected)),
                   "{label} case {id}");
        assert_eq!(code,original);
    }
    println!("{label}: 913 bytecode executions matched native C");
}
fn main() {
    check(plain::run_with_buffer,"default");
    check(optimized::run_with_buffer,"optimized");
}
RS
rustc --edition=2024 -O -Dwarnings -C link-arg=-fuse-ld=mold check.rs -o check
./check
