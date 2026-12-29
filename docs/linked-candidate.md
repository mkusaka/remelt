# Linked C modules on the signed candidate

On x86-64 Linux, the [e85560d CLI](candidate-e85560d.md) linked two
Clang 19.1.7 translation units with a signed byte and unsigned short across
the call boundary (`signext` and `zeroext`). Each pair of assembly and
bitcode inputs produced byte-identical crate files within its row.

| Clang | Remelt | Interpreter probe, both formats | Generated Rust vs native C |
| --- | --- | --- | --- |
| -O0 | default | 73952 | 144/144 each |
| -O1 | --opt | 73952 | 144/144 each |
| -O3 | default | 73952 | 144/144 each |

The interpreter check used one pair. The full 12 × 12 boundary grid ran
against each independently built release crate. Native and Rust stdout
had SHA-256 `211f21f36a64e4fefe0921e7e88cf07edc641da4b4f9755c84111593d069f6a3`.
Both formats need `llvm-link` for multi-module input. With LLVM tools off
PATH, both linked checks reported `cannot start LLVM tool` at -O1.

## Reproduce

Use an empty directory, the verified signed CLI as `remelt`, Clang and
LLVM 19, Python 3, mold and the Ohm Cargo frontend on PATH.

```bash
set -eu
cat > caller.c <<'C'
extern unsigned fold(signed char x, unsigned short y, unsigned z);
unsigned probe(unsigned x, unsigned y) {
 return fold((signed char)x, (unsigned short)y, x + y) ^ (y >> 3);
}
C
cat > callee.c <<'C'
unsigned fold(signed char x, unsigned short y, unsigned z) {
 return (unsigned)x * 31u + y * 73u + z;
}
C
cat > driver.c <<'C'
#include <stdio.h>
extern unsigned probe(unsigned,unsigned);
int main(void) {
 unsigned x,y;
 while (scanf("%u %u",&x,&y)==2) printf("%u\n",probe(x,y));
}
C
cat > main.rs <<'RS'
#![forbid(unsafe_code)]
fn main() {
    for line in std::io::stdin().lines() {
        let args: Vec<u64> = line.unwrap().split_whitespace()
            .map(|n| n.parse().unwrap()).collect();
        println!("{}", remelt_generated::run("probe", &args, 1000).unwrap());
    }
}
RS
python3 - <<'PY' > cases
from itertools import product
grid = [0,1,127,128,255,256,32767,65535,65536,2147483647,2147483648,4294967295]
for x,y in product(grid, repeat=2):
    print(x,y)
PY
export RUSTFLAGS="-C link-arg=-fuse-ld=mold"
for level in 0 1 3; do
    flags=()
    if [ "$level" = 1 ]; then flags=(--opt); fi
    clang -O"$level" -fuse-ld=mold caller.c callee.c driver.c -o native
    ./native < cases > native.out
    for src in caller callee; do
        clang -O"$level" -emit-llvm -c "$src.c" -o "$src.bc"
        clang -O"$level" -emit-llvm -S "$src.c" -o "$src.ll"
    done
    for ext in ll bc; do
        inputs=("caller.$ext" --link "callee.$ext" "${flags[@]}")
        remelt check "${inputs[@]}"
        remelt run "${inputs[@]}" -- probe 255 65536
        remelt emit "${inputs[@]}" --emit crate -o "gen$level$ext"
    done
    diff -qr "gen${level}ll" "gen${level}bc"
    for ext in ll bc; do
        dir="gen$level$ext"
        cp main.rs "$dir/src/"
        CARGO_TARGET_DIR="$PWD/$dir/target" cargo run --release --offline -j 1 \
            --manifest-path "$dir/Cargo.toml" < cases > "$ext.out"
        cmp native.out "$ext.out"
    done
    sha256sum native.out ll.out bc.out
done
```
