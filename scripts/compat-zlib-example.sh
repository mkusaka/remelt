#!/usr/bin/env bash
# Exercise zlib's freestanding upstream example and all of its assertions.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${CLANG:=clang}" "${LLVM_LINK:=llvm-link}" "${OPT:=opt}"
source scripts/zlib-source.sh
cargo build --offline --locked --quiet --bin remelt
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
extract_zlib_source
cd zlib-1.3.1
units=(deflate trees inflate inftrees inffast adler32 crc32 zutil)
flags=(-O2 -DZ_SOLO -I. -ftrivial-auto-var-init=zero)
"$CLANG" "${flags[@]}" -fuse-ld=mold test/example.c "${units[@]/%/.c}" -o native
./native
# No guest stdout, stderr or process exit. Preserve every failure branch.
cat >client.c <<'C'
#include <stdio.h>
#include <stdlib.h>
#define printf(...) ((void)0)
#define fprintf(...) ((void)0)
#define exit(status) __builtin_trap()
#include "test/example.c"
C
"$CLANG" "${flags[@]}" -c -emit-llvm client.c "${units[@]/%/.c}"
"$LLVM_LINK" client.bc "${units[@]/%/.bc}" -o all.bc
"$OPT" -passes='internalize,globaldce' -internalize-public-api-list=main -S all.bc -o linked.ll
for mode in baseline optimized; do
    args=()
    if [[ $mode == optimized ]]; then args=(--opt); fi
    result=$("$remelt" run linked.ll "${args[@]}" --fuel 500000000 -- main 0 0)
    [[ $result == 0 ]]
    "$remelt" emit linked.ll "${args[@]}" > probe.rs
    echo 'fn main(){ assert_eq!(run("main", &[0,0], 500000000), Ok(0)); }' >>probe.rs
    rustc --edition=2024 -Dwarnings -C link-arg=-fuse-ld=mold probe.rs -o probe
    ./probe
    echo "zlib Z_SOLO example passed ($mode)"
done
