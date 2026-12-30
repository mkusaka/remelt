#!/usr/bin/env bash
# Compare unmodified Lua binary serialization with a native loader and VM.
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
#include "lobject.h"
#include "lopcodes.h"
#include "lundump.h"
#include <string.h>
typedef struct { char *out; unsigned used, cap; } Sink;
static int write_chunk(lua_State *L, const void *p, size_t n, void *data) {
    Sink *s=data;
    if (n>s->cap-s->used) return 7;
    memcpy(s->out+s->used,p,n);
    s->used+=(unsigned)n;
    return 0;
}
unsigned probe(char *out, unsigned i, unsigned cap) {
    Instruction code[] = {
        CREATE_ABx(OP_LOADK,0,0),
        CREATE_ABCk(OP_RETURN1,0,2,0,0)
    };
    TValue k[5];
    setivalue(&k[0],(lua_Integer)i*65537-12345);
    setfltvalue(&k[1],(double)i*0.5);
    setnilvalue(&k[2]);
    setbtvalue(&k[3]);
    setbfvalue(&k[4]);
    ls_byte lines[2] = {1,0};
    Proto p={0};
    p.sizecode=2;
    p.code=code;
    p.maxstacksize=2;
    p.k=k;
    p.sizek=5;
    p.linedefined=i;
    p.lastlinedefined=i+2;
    p.lineinfo=lines;
    p.sizelineinfo=2;
    Proto *children[]={&p};
    Proto parent=p;
    parent.p=children;
    parent.sizep=(i>>1)&1;
    Sink sink={out,0,cap};
    int status=luaU_dump(NULL,&parent,write_chunk,&sink,i&1);
    return (unsigned)status<<16 | sink.used;
}
C
for file in ldump client; do
    "$CLANG" "-O$LUA_OPT" -emit-llvm -c "$file.c" -o "$file.bc"
done
"$LLVM_LINK" -S ldump.bc client.bc -o linked.ll
"$remelt" check linked.ll
cat > native.c <<'C'
#include "lua.h"
#include "lauxlib.h"
#include <stdint.h>
#include <stdio.h>
#include <string.h>
unsigned probe(char *, unsigned, unsigned);
int main(void) {
    lua_State *L=luaL_newstate();
    if (!L) return 1;
    unsigned loaded=0, partial=0;
    for (unsigned i=0;i<256;i++) {
        char data[256];
        memset(data,0xa5,sizeof data);
        unsigned cap=i<128?256:i-128;
        uint32_t r=probe(data,i,cap);
        if (!(r>>16)) {
            if (luaL_loadbufferx(L,data,r,"test","b") || lua_pcall(L,0,1,0)) return 2;
            if (!lua_isinteger(L,-1) || lua_tointeger(L,-1)!=(lua_Integer)i*65537-12345) return 3;
            lua_pop(L,1);
            ++loaded;
        } else if ((r>>16)==7) ++partial;
        else return 4;
        fwrite(&r,4,1,stdout);
        fwrite(data,1,sizeof data,stdout);
    }
    lua_close(L);
    fprintf(stderr,"%u loaded and executed, %u writer errors\n",loaded,partial);
    return loaded<128 || !partial;
}
C
"$CLANG" -O1 -fuse-ld=mold lapi.c lcode.c lctype.c ldebug.c ldo.c ldump.c lfunc.c lgc.c \
    llex.c lmem.c lobject.c lopcodes.c lparser.c lstate.c lstring.c ltable.c ltm.c lundump.c \
    lvm.c lzio.c lauxlib.c client.c native.c -lm -o native
./native > answers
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
    assert_eq!(rows.len(),256*260);
    for (i,row) in rows.chunks_exact(260).enumerate() {
        let cap=if i<128 {256} else {i-128};
        let mut data=[0xa5;256];
        let expected=u32::from_le_bytes(row[..4].try_into().unwrap());
        assert_eq!(run("probe",&mut data,&[i as u64,cap as u64],1_000_000),Ok(expected.into()),"case {i}");
        assert_eq!(data,&row[4..],"chunk {i}");
    }
    println!("256 Lua chunk writer cases matched native C");
}
RS
rustc --edition=2024 -Dwarnings -C link-arg=-fuse-ld=mold "${args[@]}" probe.rs -o probe
./probe
done
