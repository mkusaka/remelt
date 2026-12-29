#!/usr/bin/env bash
# Generate two equivalent C spellings, compare every byte pair, and
# model-check the actual emitted scalar implementations.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --offline --locked --lib --bin remelt
compiler=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
verifier=$(command -v "${KANI:-kani}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"

cat > pair.c <<'C'
unsigned char pair(unsigned char x, unsigned char y) {
    unsigned char v = x + y;
#ifdef BRANCH
    if (x < y) v ^= 90;
    else v ^= 60;
#else
    v ^= x < y ? 90 : 60;
#endif
    return v;
}
C
cat > driver.c <<'C'
#include <stdint.h>
#include <stdio.h>
extern uint8_t pair(uint8_t, uint8_t);
int main(void) {
    for (unsigned x = 0; x < 256; ++x)
        for (unsigned y = 0; y < 256; ++y)
            if (putchar(pair(x, y)) == EOF) return 1;
    return fflush(stdout) != 0;
}
C

for form in branch choice; do
    flags=()
    if [[ $form == branch ]]; then flags=(-DBRANCH); fi
    for level in 0 2; do
        base="$form$level"
        "${CLANG:-clang}" "-O$level" "${flags[@]}" -S -emit-llvm pair.c -o "$base.ll"
        "${CLANG:-clang}" "-O$level" -fuse-ld=mold "$base.ll" driver.c -o native
        ./native > "$base.bin"
        cmp branch0.bin "$base.bin"
        "$compiler" emit "$base.ll" -o "$base.rs"
        "$compiler" emit "$base.ll" --opt -o "${base}_opt.rs"
    done
done
grep -Fq 'br i1' branch0.ll
grep -Fq ' = alloca i8' choice0.ll
grep -Fq ' = select i1' choice0.ll
grep -Fq ' = m.alloc(1)' choice0.rs
if grep -Fq ' = m.alloc(' choice0_opt.rs; then
    echo 'Expected promoted byte slots' >&2
    exit 1
fi

cat > compare.rs <<'RS'
#![forbid(unsafe_code)]
use remelt::{interpreter, opt, parser};
mod branch0;
mod branch0_opt;
mod branch2;
mod branch2_opt;
mod choice0;
mod choice0_opt;
mod choice2;
mod choice2_opt;

type Entry = fn(&str, &[u64], u64) -> Result<u64, String>;

fn compare(ir: &str, plain: Entry, optimized: Entry) {
    let native: &[u8; 65536] = include_bytes!("branch0.bin");
    let mut m = parser::parse(ir).unwrap();
    for (i, entry) in [plain, optimized].into_iter().enumerate() {
        if i == 1 {
            opt::promote(&mut m);
            opt::narrow_unsigned(&mut m);
            opt::fold(&mut m);
        }
        for (index, &byte) in native.iter().enumerate() {
            let x = (index >> 8) as u8;
            let y = index as u8;
            let args = [u64::from(x), u64::from(y)];
            let spec = x.wrapping_add(y) ^ if x < y { 90 } else { 60 };
            assert_eq!(byte, spec, "native({x},{y})");
            let expected = Ok(u64::from(byte));
            assert_eq!(interpreter::run(&m, "pair", &args, 128), expected, "interpreter({x},{y})");
            assert_eq!(entry("pair", &args, 128), expected, "generated({x},{y})");
        }
    }
}

fn main() {
    compare(include_str!("branch0.ll"), branch0::run, branch0_opt::run);
    compare(include_str!("branch2.ll"), branch2::run, branch2_opt::run);
    compare(include_str!("choice0.ll"), choice0::run, choice0_opt::run);
    compare(include_str!("choice2.ll"), choice2::run, choice2_opt::run);
    println!("Four Clang modules, two Remelt modes, two engines, 65536 byte pairs matched");
}
RS
rustc --edition=2024 -Dwarnings -C link-arg=-fuse-ld=mold --extern "remelt=$library" compare.rs
./compare

cat > proof.rs <<'RS'
#![forbid(unsafe_code)]
mod choice0_opt;
mod branch2;
mod choice2;

#[kani::proof]
#[kani::unwind(12)]
fn pair_clang_translation() {
    let x: u8 = kani::any();
    let y: u8 = kani::any();
    let args = [u64::from(x), u64::from(y)];
    let expected = Ok(u64::from(x.wrapping_add(y) ^ if x < y { 90 } else { 60 }));
    assert_eq!(choice0_opt::run("pair", &args, 128), expected);
    assert_eq!(branch2::run("pair", &args, 128), expected);
    assert_eq!(choice2::run("pair", &args, 128), expected);
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse proof.rs
