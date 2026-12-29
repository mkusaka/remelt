#!/usr/bin/env bash
# Compare the same unmodified Clang IR across native and Rust backends.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z ${REMELT:-} ]]; then
    cargo build --locked --release --bin remelt
    REMELT="${CARGO_TARGET_DIR:-target}/release/remelt"
fi
compiler=$(realpath "$REMELT")
if [[ -n ${BASELINE_REMELT:-} ]]; then baseline=$(realpath "$BASELINE_REMELT"); fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
cat > reduce.c <<'C'
unsigned reduce(unsigned n, unsigned x) {
    for (unsigned i = 0; i < n; ++i) x ^= i * 33;
    return x;
}
C
cat > main.c <<'C'
#include <stdio.h>
unsigned reduce(unsigned, unsigned);
int main(void) {
    unsigned x = 7;
    for (unsigned i = 0; i < 10000; ++i)
        x = reduce(8192 + (x & 255), x + i);
    printf("%u\n",x);
}
C
level=${CLANG_LEVEL:-1}
case "$level" in 1|2|3) ;; *) echo "expected CLANG_LEVEL 1, 2 or 3" >&2; exit 1;; esac
clang "-O$level" -S -emit-llvm reduce.c -o reduce.ll
clang -O3 -fuse-ld=mold reduce.ll main.c -o native
compile() {
    "$1" emit reduce.ll -o "$2.rs"
    cat >> "$2.rs" <<'RS'
fn main() {
    if std::env::args().nth(1).is_some() {
        for x in 0..16 {
            let n = std::hint::black_box(1_000_000_000 + x);
            let fuel = std::hint::black_box(100_000_000);
            let result = std::hint::black_box(entry_0(&[n, x], fuel));
            assert_eq!(result, Err("out of fuel"));
        }
        println!("out of fuel");
        return;
    }
    let mut x = 7u32;
    for i in 0..10000u32 {
        x = entry_0(&[8192 + u64::from(x & 255), u64::from(x.wrapping_add(i))], 100000).unwrap() as u32;
    }
    println!("{x}");
}
RS
    rustc -O --edition=2024 -Funsafe-code -C link-arg=-fuse-ld=mold "$2.rs"
}
compile "$compiler" current
grep -q 'let backedges=' current.rs
if [[ -n ${baseline:-} ]]; then compile "$baseline" baseline; fi
python3 - <<'PY'
from pathlib import Path
from statistics import median
import resource
import subprocess

names = ["native", "current"]
if Path("baseline").exists():
    names.append("baseline")
def seconds():
    stat = resource.getrusage(resource.RUSAGE_CHILDREN)
    return stat.ru_utime + stat.ru_stime
def compare(names, *args):
    times = {name: [] for name in names}
    answers = set()
    for _ in range(9):
        for name in names:
            before = seconds()
            answers.add(subprocess.check_output(["./" + name, *args], timeout=120))
            times[name].append(1000 * (seconds() - before))
        names.append(names.pop(0))
    if len(answers) != 1:
        raise SystemExit("checksum mismatch")
    print("checksum", answers.pop().decode().strip())
    for name, values in times.items():
        print(name, "CPU milliseconds, min / median / max",
              *(round(x, 3) for x in (min(values), median(values), max(values))))
compare(names)
compare([name for name in names if name != "native"], "exhaustion")
PY
