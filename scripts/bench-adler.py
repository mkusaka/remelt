"""Time zlib 1.3.1 adler32_z on Linux. Pass the source tree and two compilers."""
from hashlib import sha256
from pathlib import Path
import resource
from statistics import median
import subprocess
import sys
import tempfile

C = r"""
#include <stdio.h>
#include <stdlib.h>
#include "zlib.h"
int main(int argc, char **argv) {
    unsigned char bytes[65536];
    unsigned long result=0;
    for (unsigned i=0; i<65536; i++) bytes[i]=(unsigned char)(i*113+7);
    int rounds=atoi(argv[1]);
    for (int r=0; r<rounds; ++r) {
        unsigned long seed=1;
        for (unsigned i=0; i<256; ++i) {
            bytes[2]=(unsigned char)i;
            seed=adler32_z(seed,bytes,sizeof(bytes)-(seed&255));
        }
        result+=seed;
    }
    printf("%lu\n",result);
}
"""
RUST = """
fn main() {
    let mut bytes: Vec<u8> = (0..65536u32).map(|i| (i*113+7) as u8).collect();
    let mut result=0;
    let rounds: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    for _ in 0..rounds {
        let mut seed=1;
        for i in 0..=255u8 {
            bytes[2]=i;
            let n=bytes.len() as u64-(seed&255);
            seed=run_with_buffer_at::<1>("adler32_z",std::hint::black_box(&mut bytes),
                &[seed,n],1_000_000).unwrap();
        }
        result+=seed;
    }
    println!("{result}");
}
"""


def cpu():
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return r.ru_utime + r.ru_stime


if len(sys.argv) != 4:
    sys.exit("usage: bench-adler.py ZLIB_DIR BASELINE CANDIDATE")
source, *compilers = [Path(x).resolve() for x in sys.argv[1:]]
kernel = source / "adler32.c"
if sha256(kernel.read_bytes()).hexdigest() != "9cd1443a24ff2a3053961695bd432035c58347386a420d3388232376ebabe211":
    sys.exit("expected zlib 1.3.1 adler32.c")
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    (root / "driver.c").write_text(C)
    subprocess.run(["clang", "-O3", "-fuse-ld=mold", "-I", source, kernel, "driver.c",
                    "-o", "native"], cwd=root, check=True)
    subprocess.run(["clang", "-O1", "-S", "-emit-llvm", kernel, "-o", "input.ll"],
                   cwd=root, check=True)
    names = ["native", "baseline", "candidate"]
    for compiler, name in zip(compilers, names[1:]):
        code = subprocess.check_output([compiler, "emit", "input.ll", "--opt"], cwd=root, text=True)
        if name == "candidate" and "let window=view_window::<" not in code:
            sys.exit("expected at least one coalesced read window")
        (root / (name + ".rs")).write_text(code + RUST)
        subprocess.run(["rustc", "--edition=2024", "-O", "-Dwarnings", "-C",
                        "link-arg=-fuse-ld=mold", name + ".rs"], cwd=root, check=True)
    samples = {name: [] for name in names}
    answers = set()
    for _ in range(6):
        for name in names:
            rounds = 1 if name == "baseline" else 8
            start = cpu()
            result = int(subprocess.check_output([root / name, str(rounds)], timeout=120))
            samples[name].append((cpu() - start) / rounds)
            answers.add(divmod(result, rounds))
        names.append(names.pop(0))
    if len(answers) != 1 or next(iter(answers))[1]:
        sys.exit("checksum mismatch")
    print("checksum", answers.pop()[0])
    for name, values in samples.items():
        print(name, "CPU ms per 256 calls min/median/max",
              *(round(1000*x, 3) for x in (min(values), median(values), max(values))))
