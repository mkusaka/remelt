#!/usr/bin/env bash
# Compile an unmodified upstream source file and compare against native execution.
set -euo pipefail
cd "$(dirname "$0")/.."
revision=0784374d561435f7c787a555aeab8ede699ed298
sha=c11dea580c3810de90a2222c07bbb0b0a127fb326b60ed92e4205bbaace999f1
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
file="$work/__year_to_secs.c"
if [[ -n ${MUSL_SOURCE:-} ]]; then
    cp "$MUSL_SOURCE" "$file"
else
    curl -fsSL --max-time 60 --retry 2 \
        "https://raw.githubusercontent.com/ifduyue/musl/$revision/src/time/__year_to_secs.c" -o "$file"
fi
printf '%s  %s\n' "$sha" "$file" | sha256sum --check --status
cargo build --locked --bin remelt
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
cd "$work"
cat > case.c <<'C'
#include "__year_to_secs.c"
long long year_probe(long long year) {
    int leap;
    long long secs = __year_to_secs(year, &leap);
    return secs + leap;
}
C

if [[ ${1:-} == --bench || ${1:-} == --bench-direct ]]; then
    samples=7
    repeats=1
    if [[ $1 == --bench-direct ]]; then
        samples=1
        repeats=50
    fi
    cat > timing.c <<'C'
#include <stdio.h>
#include <time.h>
long long year_probe(long long);
int main(void) {
    for (int sample = 0; sample < SAMPLES; ++sample) {
        struct timespec a, b;
        unsigned long long checksum = 0;
        clock_gettime(CLOCK_MONOTONIC, &a);
        for (int i=0; i<REPEATS; ++i)
            for (int year = -10000; year <= 10000; ++year)
                checksum += (unsigned long long)year_probe(year);
        clock_gettime(CLOCK_MONOTONIC, &b);
        long long nanos = (b.tv_sec-a.tv_sec)*1000000000LL + b.tv_nsec-a.tv_nsec;
        printf("%llu %lld\n", checksum, nanos);
    }
}
C
    clang -O2 -fuse-ld=mold -DSAMPLES="$samples" -DREPEATS="$repeats" case.c timing.c -o ctime_probe
    clang -O2 -S -emit-llvm case.c -o input.ll
    "$remelt" emit input.ll --opt -o emitted.rs
    rustc --edition=2024 --crate-type=lib -O --emit=link,asm emitted.rs
    cat > timing.rs <<'RS'
#![forbid(unsafe_code)]
fn main() {
    #[cfg(direct)]
    assert_eq!(emitted::NAME_1, "year_probe");
    for _ in 0..SAMPLES {
        let mut checksum = 0u64;
        let start = std::time::Instant::now();
        for _ in 0..REPEATS {
            for year in -10000i64..=10000 {
                #[cfg(direct)]
                let result = emitted::entry_1(&[year as u64], 1000).unwrap();
                #[cfg(not(direct))]
                let result = emitted::run("year_probe", &[year as u64], 1000).unwrap();
                checksum = checksum.wrapping_add(result);
            }
        }
        println!("{checksum} {}", start.elapsed().as_nanos());
    }
}
RS
    printf 'const SAMPLES: usize = %d; const REPEATS: usize = %d;\n' "$samples" "$repeats" >> timing.rs
    consumer=(rustc --edition=2024 -O -C link-arg=-fuse-ld=mold --extern emitted=libemitted.rlib timing.rs)
    "${consumer[@]}" --emit=link=rtime_probe,asm=dynamic.s
    if [[ $1 == --bench-direct ]]; then
        "${consumer[@]}" --cfg direct --emit=link=direct_probe,asm=direct.s
        for file in dynamic.s direct.s emitted.s; do
            echo "Selected symbol references in $file"
            grep -E '^[[:space:]]+(call|jmp|bl|mov|lea|ldr|adrp)[[:alnum:]]*[[:space:]].*emitted.*(run|dag1|entry_1)' "$file" || true
        done
        # Rotate process order and compare the complete checksums in each round.
        python3 - "$repeats" <<'PYTHON'
import os
import statistics
import sys
import tempfile

calls = 20001 * int(sys.argv[1])
names = ["ctime_probe", "rtime_probe", "direct_probe"]
cpu = [[] for _ in names]
wall = [[] for _ in names]
checksum = None
for i in range(9):
    for j in range(3):
        k = (i + j) % 3
        with tempfile.TemporaryFile() as output:
            path = "./" + names[k]
            actions = [(os.POSIX_SPAWN_DUP2, output.fileno(), 1)]
            pid = os.posix_spawn(path, [path], os.environ, file_actions=actions)
            _, status, usage = os.wait4(pid, 0)
            if status:
                sys.exit(f"{path} failed")
            output.seek(0)
            value, elapsed = map(int, output.read().split())
        if checksum is not None and value != checksum:
            sys.exit("checksum mismatch")
        checksum = value
        wall[k].append(elapsed / calls)
        cpu[k].append((usage.ru_utime + usage.ru_stime) * 1e9 / calls)
for data, label in [(wall, "wall"), (cpu, "process CPU")]:
    for name, samples in zip(names, data):
        print(f"{name} {label} ns/call median {statistics.median(samples):.2f}"
              f" range {min(samples):.2f} to {max(samples):.2f}")
PYTHON
        exit 0
    fi
    ./ctime_probe > native.samples
    ./rtime_probe > generated.samples
    cmp <(cut -d' ' -f1 native.samples) <(cut -d' ' -f1 generated.samples)
    for variant in native generated; do
        sort -n -k2 "$variant.samples" | awk -v label="$variant" 'NR==4 {print label, $2/20001, "ns per call"}'
    done
    exit 0
fi
cat > reference.c <<'C'
#include <stdio.h>
long long year_probe(long long year);
long long __year_to_secs(long long year, int *is_leap);
int main(void) {
    for (int year = -10000; year <= 10000; year++)
        printf("%lld %lld\n", year_probe(year), __year_to_secs(year, NULL));
}
C
clang -O2 -fuse-ld=mold case.c reference.c -o native
./native > expected
for level in 0 1 2 3 s z; do
    clang "-O$level" -S -emit-llvm case.c -o input.ll
    for mode in default optimized; do
        flags=()
        if [[ $mode == optimized ]]; then flags+=(--opt); fi
        "$remelt" emit input.ll "${flags[@]}" -o emitted.rs
        cat >> emitted.rs <<'RS'
fn main() {
    for year in -10000i64..=10000 {
        let probe = run("year_probe", &[year as u64], 1000).unwrap() as i64;
        let secs = run("__year_to_secs", &[year as u64, 0], 1000).unwrap() as i64;
        println!("{probe} {secs}");
    }
}
RS
        rustc --edition=2024 -Dwarnings -O -C link-arg=-fuse-ld=mold emitted.rs -o generated
        ./generated > actual
        cmp expected actual
        echo "musl __year_to_secs -O$level $mode passed 20001 year pairs"
        rm emitted.rs
    done
done
