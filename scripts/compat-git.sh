#!/usr/bin/env bash
# Replay the Git wildmatch test table with native C and both guest engines.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/compare-guest.sh
: "${CLANG:=clang}"
if [[ -n ${GIT_ARCHIVE:-} ]]; then GIT_ARCHIVE=$(realpath "$GIT_ARCHIVE"); fi
: "${LLVM_LINK:=llvm-link}" "${GIT_OPT:=2}"
case ${1:-} in
    --all) modes=(--interpret --whole --opt);;
    --interpret|--whole|--opt) modes=("$1");;
    *) echo 'Use --all, --interpret, --whole or --opt' >&2; exit 2;;
esac
case $GIT_OPT in 0|1|2|3|s|z) ;; *) echo 'Invalid GIT_OPT' >&2; exit 2;; esac
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
if [[ -n ${GIT_ARCHIVE:-} ]]; then
    cp "$GIT_ARCHIVE" git.tgz
else
    curl -fsSL --retry 2 --max-time 120 https://codeload.github.com/git/git/tar.gz/refs/tags/v2.49.0 -o git.tgz
fi
echo '1bfeeafc78036e78c7b422219473987a6fa79bfdc1da673fcf20e4901399e09f  git.tgz' | sha256sum -c --status
tar -xzf git.tgz --wildcards 'git-2.49.0/*.h' git-2.49.0/{wildmatch,ctype,hex-ll}.c git-2.49.0/t/t3070-wildmatch.sh
cd git-2.49.0
cat > client.c <<'C'
#include "wildmatch.h"
int probe(const char *data, unsigned offset, unsigned flags) {
    return wildmatch(data+offset, data, flags);
}
C
cat > native.c <<'C'
#include <stdio.h>
int probe(const char *, unsigned, unsigned);
int main(void) {
    unsigned flags,offset,expected,len,count=0;
    char data[4096];
    while(scanf("%u %u %u %u",&flags,&offset,&expected,&len)==4) {
        if (len>sizeof data || offset>=len) return 1;
        for(unsigned i=0;i<len;i++) {
            unsigned x;
            if(scanf("%2x",&x)!=1) return 2;
            data[i]=(char)x;
        }
        if (probe(data,offset,flags)!=expected) {
            fprintf(stderr,"Unexpected native result for case %u\n",count);
            return 3;
        }
        count++;
    }
    return count==757 ? 0 : 4;
}
C
python3 - <<'PY' > answers
from pathlib import Path
import shlex
import re
text=Path('t/t3070-wildmatch.sh').read_text().replace(chr(92)+'\n','')
def emit(flag, expected, name, pattern):
    data=(name+'\0'+pattern+'\0').encode()
    print(flag, len(name.encode())+1, expected, len(data), data.hex())
rows=[shlex.split(line,comments=True) for line in text.splitlines() if line.startswith('match ')]
assert len(rows)==189
for row in rows:
    assert len(row) in (7,11) and set(row[1:5]) <= {'0','1'}
    for flag,want in zip([2,3,0,1],row[1:5]):
        emit(flag,1-int(want),*row[-2:])
slow=re.search(r'test-tool wildmatch wildmatch\s+(a+b)\s+"([a*]+)"',text)
assert slow
emit(2,1,*slow.groups())
PY
"$CLANG" -O2 -fuse-ld=mold wildmatch.c ctype.c hex-ll.c client.c native.c -o native
./native <answers
for file in wildmatch ctype hex-ll client; do
    "$CLANG" "-O$GIT_OPT" -emit-llvm -c "$file.c" -o "$file.bc"
done
"$LLVM_LINK" -S wildmatch.bc ctype.bc hex-ll.bc client.bc -o linked.ll
cat >compare.rs <<'RS'
fn compare(run: impl Fn(&str, &mut [u8], &[u64], u64) -> Result<u64,String>) {
    let rows=include_str!("answers");
    assert_eq!(rows.lines().count(),757);
    for (i,row) in rows.lines().enumerate() {
        let mut fields=row.split_whitespace();
        let mut number=||fields.next().unwrap().parse::<u64>().unwrap();
        let (flags,offset,expected,len)=(number(),number(),number(),number());
        let hex=fields.next().unwrap();
        let mut bytes:Vec<_>=(0..hex.len()).step_by(2).map(|j|u8::from_str_radix(&hex[j..j+2],16).unwrap()).collect();
        assert_eq!(bytes.len() as u64,len);
        let original=bytes.clone();
        assert_eq!(run("probe",&mut bytes,&[offset,flags],1_000_000),Ok(expected),"case {i} {original:?}");
        assert_eq!(bytes,original);
    }
    println!("757 Git wildmatch results matched upstream expectations and native C");
}
RS
run_comparisons
