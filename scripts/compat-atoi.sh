#!/usr/bin/env bash
# Exercise unmodified musl atoi and its character predicates with valid decimal inputs.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/reuse-compat-rust.sh
revision=0784374d561435f7c787a555aeab8ede699ed298
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for path in src/stdlib/atoi.c include/ctype.h; do
    if [[ -n ${MUSL_ATOI_DIR:-} ]]; then
        cp "$MUSL_ATOI_DIR/${path##*/}" "$work/"
    else
        curl -fsSL --max-time 60 --retry 2 \
            "https://raw.githubusercontent.com/ifduyue/musl/$revision/$path" -o "$work/${path##*/}"
    fi
done
cargo build --quiet --offline --locked --bin remelt
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
cd "$work"
sha256sum --check --status <<'CHECK'
76cf48cf82b18f7f5350209e453e5ad003d7a75c60a64b9c5c5d6db0f4e9db27  atoi.c
0bf45ee657538bf2033a9a17f286f5a4cbcba22a19667deb28d43ac8952c6d30  ctype.h
CHECK
cat > driver.c <<'C'
#include <stdio.h>
int atoi(const char *);
int main(void) {
    char input[128];
    while (fgets(input, sizeof input, stdin)) printf("%d\n", atoi(input));
    return ferror(stdin);
}
C
python3 - <<'PY'
with open("inputs","w") as data, open("expected","w") as oracle:
    for i,x in enumerate([*range(-32768,32768), -2147483648,2147483647]):
        ws = ["", " ", "\t", "\v", "\f", "\r", "  \t"][i%7]
        sign = "-" if x<0 else "+" if i%3 else ""
        print(ws + sign + "0"*(i%5) + str(abs(x)) + "x17",file=data)
        print(x,file=oracle)
    for s in ("","-","+"," --1","x5","- 2"):
        print(s,file=data)
        print(0,file=oracle)
PY
cat >check.rs <<'RS'
#![forbid(unsafe_code)]
type Entry=fn(&str,&mut [u8],&[u64],u64)->Result<u64,String>;
fn main() {
    let inputs = std::fs::read("inputs").unwrap();
    let answers = std::fs::read_to_string("expected").unwrap();
    let mut count=0;
    for (input, expected) in inputs.split_inclusive(|b|*b==10).zip(answers.lines()) {
        let mut data=input.to_vec();
        data.push(0);
        let answer=expected.parse::<i32>().unwrap();
        for &(name,run) in CHECKS {
            assert_eq!(run("atoi",&mut data,&[],10000).unwrap() as i32,answer,"{name} row {count}");
            assert_eq!(&data[..input.len()],input);
            assert_eq!(data[input.len()],0);
        }
        count+=1;
    }
    assert_eq!(count,65544);
    println!("{} generated calls matched",count*CHECKS.len());
}
RS
for level in 0 1 2 3 s z; do
    clang -std=c11 -I. "-O$level" -fno-builtin -S -emit-llvm atoi.c -o input.ll
    clang -fno-builtin -fuse-ld=mold input.ll driver.c -o native
    ./native < inputs > actual
    cmp expected actual
    for mode in default optimized; do
        flags=()
        if [[ $mode == optimized ]]; then flags+=(--opt); fi
        id="level_${level}_$mode"
        "$remelt" emit input.ll "${flags[@]}" -o "$id.rs"
        declare_compat_module "$id" >> check.rs
        printf '("-O%s %s", %s::run_with_buffer),\n' "$level" "$mode" "$id" >> list
        printf 'musl atoi -O%s %s %s source bytes\n' "$level" "$mode" "$(wc -c < "$id.rs")"
    done
done
echo 'const CHECKS:&[(&str,Entry)]=&[' >> check.rs
cat list >> check.rs
echo '];' >> check.rs
rustc --edition=2024 -Dwarnings -O -C link-arg=-fuse-ld=mold check.rs -o check
./check
