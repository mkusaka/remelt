"""Compare two read-only streams, including the public region interface."""
from pathlib import Path
import resource
from statistics import median
import subprocess
import sys
import tempfile

KERNEL = """
#include <stdint.h>
uint32_t dot(const uint16_t *a, const uint16_t *b, uint64_t n) {
    uint32_t sum=0;
    for (uint64_t i=0; i<n; ++i) sum+=(uint32_t)a[i]*b[i];
    return sum;
}
"""
C = r"""
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
uint32_t dot(const uint16_t *, const uint16_t *, uint64_t);
int main(int argc, char **argv) {
    uint32_t seed=atoi(argv[1]);
    uint16_t data[16384];
    for (unsigned i=0; i<16384; ++i) data[i]=(uint16_t)(i*113+seed);
    for (unsigned i=0; i<1024; ++i) seed+=dot(data,data+8192,8192-(seed&255));
    printf("%u\n",seed);
}
"""
RUST = """
fn main() {
    use RegionArg::{Offset, Scalar};
    let mut seed:u32=std::env::args().nth(1).unwrap().parse().unwrap();
    let mut data:Vec<u8>=(0..16384u32).flat_map(|i|
        ((i*113+seed) as u16).to_le_bytes()).collect();
    for _ in 0..1024 {
        let n=8192-u64::from(seed&255);
        let args=[Offset(0),Offset(16384),Scalar(n)];
        seed=seed.wrapping_add(run_with_region("dot",std::hint::black_box(&mut data),
            &args,300000).unwrap() as u32);
    }
    println!("{seed}");
}
"""


def cpu():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return 1000 * (usage.ru_utime + usage.ru_stime)


if len(sys.argv) != 3 or sys.byteorder != "little":
    sys.exit("usage: bench-dot.py BASELINE CANDIDATE (little endian)")
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    (root / "kernel.c").write_text(KERNEL)
    (root / "main.c").write_text(C)
    subprocess.run(["clang", "-O3", "-fuse-ld=mold", "kernel.c", "main.c", "-o", "native"],
                   cwd=root, check=True)
    subprocess.run(["clang", "-O1", "-S", "-emit-llvm", "kernel.c", "-o", "input.ll"],
                   cwd=root, check=True)
    order = ["native", "baseline", "candidate"]
    for compiler, name in zip(sys.argv[1:], order[1:]):
        code = subprocess.check_output([Path(compiler).resolve(), "emit", "input.ll", "--opt"],
                                       cwd=root, text=True)
        if name == "candidate" and ".zip(rest2)" not in code:
            sys.exit("expected two checked streams")
        (root / (name + ".rs")).write_text(code + RUST)
        subprocess.run(["rustc", "--edition=2024", "-O", "-Dwarnings", "-C",
                        "link-arg=-fuse-ld=mold", name + ".rs"], cwd=root, check=True)
    samples = {name: [] for name in order}
    for i in range(12):
        answers = set()
        for name in order:
            start = cpu()
            answers.add(subprocess.check_output([root / name, str(13+i)], timeout=120))
            samples[name].append(cpu() - start)
        if len(answers) != 1:
            sys.exit("checksum mismatch")
        order.append(order.pop(0))
    for name, row in samples.items():
        print(name, "CPU ms min/median/max", *(round(t, 3) for t in (min(row), median(row), max(row))))
