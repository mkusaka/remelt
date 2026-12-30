#!/usr/bin/env bash
# Exercise the SQLite amalgamation through a small in-memory client.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/compare-guest.sh
: "${CLANG:=clang}"
if [[ -n ${SQLITE_ARCHIVE:-} ]]; then SQLITE_ARCHIVE=$(realpath "$SQLITE_ARCHIVE"); fi
: "${SQLITE_OPT:=2}"
case ${1:-} in
    --all) modes=(--interpret --whole --opt);;
    --interpret|--whole|--opt) modes=("$1");;
    *) echo 'Use --all, --interpret, --whole or --opt' >&2; exit 2;;
esac
case $SQLITE_OPT in 0|1|2|3|s|z) ;; *) echo 'Invalid SQLITE_OPT' >&2; exit 2;; esac
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
if [[ -n ${SQLITE_ARCHIVE:-} ]]; then
    cp "$SQLITE_ARCHIVE" sqlite.zip
else
    curl -fsSL --retry 2 --max-time 120 https://www.sqlite.org/2025/sqlite-amalgamation-3490100.zip -o sqlite.zip
fi
echo '6cebd1d8403fc58c30e93939b246f3e6e58d0765a5cd50546f16c00fd805d2c3  sqlite.zip' | sha256sum -c --status
python3 -m zipfile -e sqlite.zip .
cd sqlite-amalgamation-3490100
cat > client.c <<'C'
#define SQLITE_THREADSAFE 0
#define SQLITE_OMIT_LOAD_EXTENSION 1
#define SQLITE_OMIT_AUTOINIT 1
#include "sqlite3.c"
int probe(char *data, unsigned op, unsigned i) {
    char *other = data+256;
    switch (op) {
    case 0: return sqlite3_complete(data);
    case 1: return sqlite3_strglob(data,other);
    case 2: return sqlite3_strlike(data,other,'!');
    case 3: return sqlite3_stricmp(data,other);
    case 4: return sqlite3_strnicmp(data,other,i);
    case 5: return sqlite3_keyword_check(data,(int)i);
    case 6: {
        const char *word;
        int n;
        if (i>=(unsigned)sqlite3_keyword_count()) return -1;
        if (sqlite3_keyword_name((int)i,&word,&n) || n<1 || n>255) return -2;
        memcpy(other,word,n);
        return sqlite3_keyword_check(word,n) ? n : -3;
    }
    case 8: {
        u8 *p=(u8 *)other;
        u64 value, decoded;
        u32 small;
        memcpy(&value,data,sizeof value);
        int n=sqlite3PutVarint(p,value);
        if (n<1 || n>9 || sqlite3GetVarint(p,&decoded)!=n || decoded!=value) return -5;
        if (getVarint32(p,small)!=n || small!=(value>SQLITE_MAX_U32 ? SQLITE_MAX_U32 : value)) return -6;
        sqlite3Put4byte(p+16,small);
        if (sqlite3Get4byte(p+16)!=small) return -7;
        return n;
    }
    default: {
        unsigned j=0, pos=0;
        while(data[j]) {
            int kind=0;
            int n=sqlite3GetToken((unsigned char *)data+j,&kind);
            if (n<=0 || n>255 || pos>254 || kind<0 || kind>255) return -4;
            other[pos++]=(char)kind;
            other[pos++]=(char)n;
            j+=n;
        }
        return (int)pos;
    }
    }
}
C
cat > native.c <<'C'
#include <stdio.h>
#include <stdint.h>
int probe(char *, unsigned, unsigned);
int main(void) {
    uint32_t args[2];
    char data[512];
    while (fread(args,8,1,stdin)==1) {
        if (fread(data,512,1,stdin)!=1) return 1;
        int32_t result=probe(data,args[0],args[1]);
        if ((args[0]==6 && args[1]<147 && result<=0) || (args[0]>=7 && result<0)) return 2;
        fwrite(&result,4,1,stdout);
        fwrite(data,512,1,stdout);
    }
}
C
python3 - <<'PY' > inputs
from struct import pack
from sys import stdout
def emit(op,i,a='',b=''):
    assert max(len(a.encode()),len(b.encode()))<256
    stdout.buffer.write(pack('<II256s256s',op,i,a.encode(),b.encode()))
for i in range(149):
    emit(6,i)
for s in ["", "SELECT 1;", "SELECT ';'", "SELECT 1; -- trailing", "/*", "END;",
          "CREATE TRIGGER t AFTER INSERT ON x BEGIN SELECT 42; END;",
          "WITH t(x) AS (VALUES (1)) SELECT x FROM t;", "DEFAULT", "SeLeCt",
          "create", "not_a_keyword", "vacuum", "REINDEX", "strict", "é", "表"]:
    for suffix in ["", ";", " /* ok */", " --more", " + 10.2e-1", " 'it''s'"]:
        text=s+suffix
        for op in (0,5,7):
            emit(op,len(text.encode()),text)
for pattern in ["", "*", "a*", "*a?b", "[A-Z]*", "[^b]*", "[", "?", "%", "a%", "_b", "!%", "%A_", "%!_%", "é%", "%表%", "a", "AB"]:
    for value in ["", "a", "ab", "AB", "a/b", "A_B", "%", "_", "AAAb", "a表b", "é", "Éa"]:
        for op in (1,2,3,4):
            emit(op,len(value.encode())%4,pattern,value)
# Exercise one to nine bytes, including the ninth byte's eight data bits.
values=set(range(128))
for bit in range(7,64):
    values.update(((1<<bit)-1,1<<bit,(1<<bit)+1))
x=(1<<64)-1
while len(values)<512:
    values.add(x)
    x=(x*6364136223846793005+1) % (1<<64)
for x in sorted(values):
    stdout.buffer.write(pack('<IIQ248x',8,0,x)+b'\xa5'*256)
PY
"$CLANG" -O0 -Xclang -disable-O0-optnone -emit-llvm -c client.c -o all.bc
"${OPT:-opt}" -passes="internalize,globaldce,default<O$SQLITE_OPT>" --internalize-public-api-list=probe -S all.bc -o linked.ll
"$remelt" check linked.ll
"$CLANG" -O0 -ffunction-sections -fdata-sections -fuse-ld=mold -Wl,--gc-sections client.c native.c -lm -o native
./native <inputs >answers
cat >compare.rs <<'RS'
fn compare(run: impl Fn(&str, &mut [u8], &[u64], u64) -> Result<u64,String>) {
    let inputs=include_bytes!("inputs");
    let answers=include_bytes!("answers");
    assert_eq!(inputs.len(),1831*520);
    assert_eq!(answers.len(),1831*516);
    let number=|s:&[u8]| u32::from_le_bytes(s[..4].try_into().unwrap()) as u64;
    for (i,(src,dst)) in inputs.chunks_exact(520).zip(answers.chunks_exact(516)).enumerate() {
        let mut data=src[8..].to_vec();
        let args=[number(src),number(&src[4..])];
        if args[0]==8 {
            let x=u64::from_le_bytes(data[..8].try_into().unwrap());
            let mut remaining=x;
            let mut bytes=vec![];
            if x>=1<<56 {
                bytes.push(x as u8);
                remaining>>=8;
            } else {
                bytes.push((x & 127) as u8);
                remaining>>=7;
            }
            while remaining!=0 || (x>=1<<56 && bytes.len()<9) {
                bytes.push(0x80 | (remaining & 127) as u8);
                remaining>>=7;
            }
            bytes.reverse();
            let mut expected=data.clone();
            expected[256..256+bytes.len()].copy_from_slice(&bytes);
            let small=u32::try_from(x).unwrap_or(u32::MAX);
            expected[272..276].copy_from_slice(&small.to_be_bytes());
            assert_eq!(number(dst),bytes.len() as u64);
            assert!(expected==&dst[4..],"native encoding for {x}");
        }
        assert_eq!(run("probe",&mut data,&args,2_000_000),Ok(number(dst)),"case {i}, {args:?}");
        assert!(data==&dst[4..],"buffer mismatch, case {i}, {args:?}");
    }
    println!("1,831 SQLite lexical, pattern and integer checks matched native C");
}
RS
run_comparisons
