"""Compare borrowed load loops to Clang -O3. Pass baseline and candidate remelt."""
from pathlib import Path
import resource
from statistics import median
import subprocess
import sys
import tempfile

KERNEL = """
#include <stdint.h>
uint32_t reduce(const uint32_t *p, uint64_t n) {
    uint32_t total = 0;
    for (uint64_t i=0; i<n; ++i) total += p[i];
    return total;
}
"""
DRIVER = """
#include <stdint.h>
#include <stdio.h>
#include <inttypes.h>
uint32_t reduce(const uint32_t *, uint64_t);
int main(void) {
    uint32_t data[16384];
    for (uint32_t i=0; i<16384; ++i) data[i] = i*1664525u + 1013904223u;
    uint32_t total = 7;
    for (int j=0; j<4096; ++j)
        total += reduce(data, 16384-(total&255));
    printf("%" PRIu32 "\\n", total);
}
"""
MAIN = """
fn main() {
    let bytes: Vec<u8> = (0..16384u32).flat_map(|i|
        i.wrapping_mul(1664525).wrapping_add(1013904223).to_le_bytes()
    ).collect();
    let mut total=7u32;
    for _ in 0..4096 {
        let n=16384-u64::from(total&255);
        total=total.wrapping_add(buffer_0(std::hint::black_box(&bytes), &[n], 300000).unwrap() as u32);
    }
    println!("{total}");
}
"""


def cpu():
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return r.ru_utime + r.ru_stime


if len(sys.argv) != 3:
    sys.exit("usage: bench-borrowed.py BASELINE CANDIDATE")
compilers = [Path(x).resolve() for x in sys.argv[1:]]
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    (root / "reduce.c").write_text(KERNEL)
    (root / "main.c").write_text(DRIVER)
    subprocess.run(["clang", "-O3", "-fuse-ld=mold", "reduce.c", "main.c",
                    "-o", "native"], cwd=root, check=True)
    subprocess.run(["clang", "-O1", "-S", "-emit-llvm", "reduce.c", "-o", "reduce.ll"],
                   cwd=root, check=True)
    names = ["native", "baseline", "candidate"]
    for compiler, name in zip(compilers, names[1:]):
        code = subprocess.check_output([compiler, "emit", "reduce.ll"], cwd=root, text=True)
        if name == "candidate" and "view_stream::<4>" not in code:
            sys.exit("unexpected IR or missing stream path")
        (root / (name + ".rs")).write_text(code + MAIN)
        subprocess.run(["rustc", "--edition=2024", "-O", "-Dwarnings", "-C",
                        "link-arg=-fuse-ld=mold", name + ".rs"], cwd=root, check=True)
    samples = {name: [] for name in names}
    answers = set()
    for _ in range(6):
        for name in names:
            start = cpu()
            answers.add(subprocess.check_output([root / name], timeout=120))
            samples[name].append(cpu() - start)
        names.append(names.pop(0))
    if len(answers) != 1:
        sys.exit("checksum mismatch")
    print("checksum", answers.pop().decode().strip())
    for name, times in samples.items():
        print(name, "CPU ms min/median/max",
              *(round(1000*x, 3) for x in (min(times), median(times), max(times))))
