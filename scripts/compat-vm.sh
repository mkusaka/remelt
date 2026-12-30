#!/usr/bin/env bash
# Compare the Lua interpreter's integer shift operation with native C.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/reuse-compat-rust.sh
: "${CLANG:=clang}"
: "${LLVM_EXTRACT:=llvm-extract}"
: "${LLVM_AS:=llvm-as}"
if [[ -n ${LUA_ARCHIVE:-} ]]; then LUA_ARCHIVE=$(realpath "$LUA_ARCHIVE"); fi
cargo build --locked --offline --quiet --bin remelt
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
if [[ -n ${LUA_ARCHIVE:-} ]]; then
    cp "$LUA_ARCHIVE" lua.tar.gz
else
    curl -fsSL --retry 2 --max-time 60 https://www.lua.org/ftp/lua-5.4.7.tar.gz -o lua.tar.gz
fi
echo '9fbf5e28ef86c69858f6d3d34eccc32e911c1a28b4120ff3e84aaa70cfbf1e30  lua.tar.gz' |
    sha256sum --check --status || { echo 'Lua digest mismatch' >&2; exit 1; }
tar -xzf lua.tar.gz
cd lua-5.4.7/src
cat > oracle.c <<'C'
#include "lvm.h"
#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
_Static_assert(sizeof(lua_Integer)==8, "requires 64-bit Lua integers");
static void sample(lua_Integer x, lua_Integer y) {
    printf("%" PRIu64 " %" PRIu64 " %" PRIu64 "\n",
           (uint64_t)x, (uint64_t)y, (uint64_t)luaV_shiftl(x, y));
}
int main(void) {
    for (unsigned i=0; i<256; ++i) {
        uint64_t bits = (uint64_t)i * UINT64_C(0x9e3779b97f4a7c15);
        lua_Integer x = (lua_Integer)(bits & INT64_MAX);
        if (i&1) x = ~x;
        if (i==1) x = -1;
        if (i==2) x = INT64_MIN;
        if (i==3) x = INT64_MAX;
        for (int y=-80; y<=80; ++y) sample(x, y);
        sample(x, INT64_MIN);
        sample(x, INT64_MAX);
    }
}
C
"$CLANG" -O2 -ffunction-sections -fdata-sections -Wl,--gc-sections -fuse-ld=mold \
    lvm.c oracle.c -o native
./native > expected
cat > check.rs <<'RS'
#![forbid(unsafe_code)]
type Entry = fn(&str, &[u64], u64) -> Result<u64, String>;
fn main() {
    let text = std::fs::read_to_string("expected").unwrap();
    let cases: Vec<_> = text.lines().map(|line| {
        let mut row = line.split_whitespace().map(|s| s.parse::<u64>().unwrap());
        let args = [row.next().unwrap(), row.next().unwrap()];
        let result = row.next().unwrap();
        assert!(row.next().is_none());
        (args, result)
    }).collect();
    assert_eq!(cases.len(), 256*163);
    assert_eq!(CHECKS.len(), 12);
    for &(label, execute) in CHECKS {
        for &(args, expected) in &cases {
            assert_eq!(execute("luaV_shiftl", &args, 1000), Ok(expected), "{label} {args:?}");
        }
        println!("Lua 5.4.7 luaV_shiftl {label} passed {} calls", cases.len());
    }
}
RS
for level in 0 1 2 3 s z; do
    echo "Extracting luaV_shiftl at -O$level"
    "$CLANG" "-O$level" -S -emit-llvm lvm.c -o full.ll
    "$LLVM_EXTRACT" -S --func=luaV_shiftl full.ll -o shift.ll
    "$LLVM_AS" shift.ll -o /dev/null
    for mode in default optimized; do
        flags=()
        if [[ $mode == optimized ]]; then flags+=(--opt); fi
        id="level_${level}_$mode"
        "$remelt" emit shift.ll "${flags[@]}" -o "$id.rs"
        declare_compat_module "$id" >> check.rs
        printf '("-O%s %s", %s::run),\n' "$level" "$mode" "$id" >> entries
    done
done
echo 'const CHECKS: &[(&str, Entry)] = &[' >> check.rs
cat entries >> check.rs
echo '];' >> check.rs
rustc --edition=2024 -C link-arg=-fuse-ld=mold -O -Dwarnings check.rs -o check
./check
