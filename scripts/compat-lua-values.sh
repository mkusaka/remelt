#!/usr/bin/env bash
# Exercise unmodified Lua numeric and source-location utilities.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${CLANG:=clang}"
if [[ -n ${LUA_ARCHIVE:-} ]]; then LUA_ARCHIVE=$(realpath "$LUA_ARCHIVE"); fi
: "${LLVM_LINK:=llvm-link}" "${OPT:=opt}" "${LUA_OPT:=2}"
case ${1:-} in
    --all) modes=(--interpret --whole --opt);;
    --interpret|--whole|--opt) modes=("$1");;
    *) echo 'Use --all, --interpret, --whole or --opt' >&2; exit 2;;
esac
case $LUA_OPT in 0|1|2|3|s|z) ;; *) echo 'Invalid LUA_OPT' >&2; exit 2;; esac
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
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
cat > client.c <<'C'
#include "lvm.h"
#include "lcode.h"
#include "llex.h"
#include "lopcodes.h"
#include <stdint.h>
#include <string.h>
// A jump among at most 40 instructions cannot exceed the signed offset.
l_noret luaX_syntaxerror(LexState *ls, const char *msg) { __builtin_trap(); }
uint64_t probe(char *out, unsigned kind, unsigned i, double x, double y) {
    lua_Integer n = 0;
    switch (kind) {
    case 0: {
        int ok = luaV_flttointeger(x, &n, i%3);
        memcpy(out, &n, sizeof n);
        return ok;
    }
    case 1: {
        TValue obj;
        if (i%3==0) { setfltvalue(&obj,x); }
        else if (i%3==1) { setivalue(&obj,-(lua_Integer)i); }
        else { setnilvalue(&obj); }
        int ok = luaV_tointegerns(&obj, &n, (i/3)%3);
        memcpy(out, &n, sizeof n);
        return ok;
    }
    case 2: {
        double v = luaV_modf(NULL,x,y);
        memcpy(out, &v, sizeof v);
        return 0;
    }
    case 3: return luaO_utf8esc(out, i);
    case 4: return luaO_hexavalue(i);
    case 5: return luaO_ceillog2(i);
    case 7: {
        Instruction code[40];
        Proto p = {0};
        FuncState fs = {0};
        fs.f = &p;
        fs.pc = 5 + (i >> 2) % 36;
        p.code = code;
        p.is_vararg = i & 1;
        fs.needclose = (i >> 1) & 1;
        p.numparams = i % 32;
        int end = fs.pc - 4;
        for (int j=0;j<end;j++) {
            int dest = (i & 256) ? (j+1)%end : j+1;
            code[j]=CREATE_sJ(OP_JMP,OFFSET_sJ+dest-j-1,0);
        }
        code[end]=CREATE_ABCk(OP_RETURN0,0,1,0,0);
        code[end+1]=CREATE_ABCk(OP_RETURN1,1,2,0,0);
        code[end+2]=CREATE_ABCk(OP_RETURN,2,3,0,0);
        code[end+3]=CREATE_ABCk(OP_TAILCALL,3,1,0,0);
        luaK_finish(&fs);
        memcpy(out,code,fs.pc*sizeof(*code));
        return fs.pc;
    }
    default: luaO_chunkid(out,out+64,i); return 0;
    }
}
C
cat > native.c <<'C'
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <math.h>
uint64_t probe(char *, unsigned, unsigned, double, double);
static void sample(unsigned k, unsigned i, double x, double y) {
    char data[192];
    memset(data,0xa5,sizeof data);
    if (k==6) {
        for (unsigned j=0;j<i;j++) data[64+j]='a'+j%26;
        if (i) data[64]="=@ax"[i%4];
        if (i>10 && i%4==3) data[74]='\n';
        data[64+i]=0;
    }
    uint64_t args[]={k,i,0,0};
    memcpy(args+2,&x,8); memcpy(args+3,&y,8);
    fwrite(args,8,4,stdout);
    fwrite(data,1,sizeof data,stdout);
    uint64_t r=probe(data,k,i,x,y);
    fwrite(&r,8,1,stdout);
    fwrite(data,1,sizeof data,stdout);
}
int main(void) {
    double special[]={0.,-0.,1.,-1.,0.25,-0.25,0x1p63,-0x1p63,0x1.fffffffffffffp62,INFINITY,-INFINITY,NAN};
    for (unsigned k=0;k<2;k++)
        for (unsigned i=0;i<108;i++) sample(k,i,special[i/9],1.);
    for (unsigned i=0;i<256;i++) {
        sample(2,i,((int)i-128)*0.25,(i&1)?-3.5:3.5);
        sample(3,i,i*0.5,1);
        sample(4,"0123456789abcdefABCDEF"[i%22],0,1);
        sample(5,(1u<<(i%31))+(i/31),0,1);
    }
    for (unsigned i=7;i<32;i++) {
        sample(3,(1u<<i)-1,0,1);
        if (i<31) sample(3,1u<<i,0,1);
    }
    for (unsigned i=0;i<128;i++) sample(6,i,0,1);
    for (unsigned i=0;i<144;i++) { sample(7,i,0,1); sample(7,i+256,0,1); }
}
C
"$CLANG" -O2 -ffunction-sections -fdata-sections -Wl,--gc-sections -fuse-ld=mold \
    lvm.c lcode.c lobject.c lctype.c client.c native.c -lm -o native
./native > answers
for file in lvm lcode lobject lctype client; do
    "$CLANG" "-O$LUA_OPT" -emit-llvm -c "$file.c" -o "$file.bc"
done
"$LLVM_LINK" lvm.bc lcode.bc lobject.bc lctype.bc client.bc -o all.bc
"$OPT" -passes=internalize,globaldce --internalize-public-api-list=probe -S all.bc -o linked.ll
for mode in "${modes[@]}"; do
rm -f probe.rs
args=()
if [[ $mode == --interpret ]]; then
    args=(--extern "remelt=$library")
    cat > probe.rs <<'RS'
#![forbid(unsafe_code)]
fn main() {
    let mut m = remelt::parser::parse(&std::fs::read_to_string("linked.ll").unwrap()).unwrap();
    for optimized in [false, true] {
        if optimized {
            remelt::opt::promote(&mut m);
            remelt::opt::narrow_unsigned(&mut m);
            remelt::opt::fold(&mut m);
        }
        compare(|name, data, args, fuel| remelt::interpreter::run_with_buffer(&m, name, data, args, fuel));
    }
}
RS
else
    if [[ $mode == --opt ]]; then args=(--opt); fi
    "$remelt" emit linked.ll "${args[@]}" -o probe.rs
    echo 'fn main() { compare(run_with_buffer); }' >> probe.rs
    args=()
fi
cat >>probe.rs <<'RS'
fn compare(run: impl Fn(&str, &mut [u8], &[u64], u64) -> Result<u64, String>) {
    let rows=include_bytes!("answers");
    assert_eq!(rows.len(),1705*424);
    for (idx,row) in rows.chunks_exact(424).enumerate() {
        let word=|i:usize| u64::from_le_bytes(row[i..i+8].try_into().unwrap());
        let args=[word(0),word(8),word(16),word(24)];
        let mut data=row[32..224].to_vec();
        assert_eq!(run("probe",&mut data,&args,1_000_000),Ok(word(224)),"row {idx} {args:?}");
        assert_eq!(data,&row[232..],"row {idx} {args:?}");
    }
    println!("1,705 Lua value, source and bytecode cases matched native C");
}
RS
rustc --edition=2024 -Dwarnings -C link-arg=-fuse-ld=mold "${args[@]}" probe.rs -o probe
./probe
done
