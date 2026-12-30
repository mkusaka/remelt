"""Linux only. Compare one shared C main linked to C or core-only Rust."""
import os
from pathlib import Path
from statistics import median
import subprocess
import sys
import tempfile

MAIN = r"""
#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
uint64_t kernel_probe(uint32_t seed);
int main(int argc, char **argv) {
    if (argc != 2) return 1;
    uint32_t seed = (uint32_t)strtoul(argv[1], 0, 10);
    printf("%" PRIu64 "\n", kernel_probe(seed));
}
"""

# No foreign pointers. Both wrappers own their inputs and consume results.
CASES = {
    "mix": (
        """uint32_t mix(uint32_t x) {
    return (x ^ (x >> 11)) * 1664525u + 1013904223u;
}
""",
        """uint64_t kernel_probe(uint32_t seed) {
    for (unsigned i=0; i<16000000; ++i) seed=mix(seed);
    return seed;
}
""",
        """pub extern "C" fn kernel_probe(mut seed: u32) -> u64 {
    for _ in 0..16000000 {
        let Ok(x)=entry_0(&[u64::from(seed)], 16) else {return u64::MAX};
        seed=x as u32;
    }
    u64::from(seed)
}
"""),
    "reduce": (
        """uint32_t reduce(const uint32_t *p, uint64_t n) {
    uint32_t total=0;
    for (uint64_t i=0; i<n; ++i) total+=p[i];
    return total;
}
""",
        """uint64_t kernel_probe(uint32_t seed) {
    uint32_t data[16384];
    for (unsigned i=0; i<16384; ++i) data[i]=i*1664525u+1013904223u;
    for (unsigned j=0; j<4096; ++j) seed+=reduce(data,16384-(seed&255));
    return seed;
}
""",
        """pub extern "C" fn kernel_probe(mut seed: u32) -> u64 {
    let mut bytes=[0u8;65536];
    for (i, word) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        *word=(i as u32).wrapping_mul(1664525).wrapping_add(1013904223).to_le_bytes();
    }
    for _ in 0..4096 {
        let n=16384-u64::from(seed&255);
        let Ok(x)=buffer_0(&bytes,&[n],300000) else {return u64::MAX};
        seed=seed.wrapping_add(x as u32);
    }
    u64::from(seed)
}
"""),
}


# A large Python parent's high-water mark can dominate ru_maxrss when
# measuring small binaries. Spawn and reap them from a small C process.
METER = r"""
#define _GNU_SOURCE
#include <stdio.h>
#include <spawn.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>
int main(int argc, char **argv) {
    pid_t pid;
    int status;
    struct rusage usage;
    if (argc != 3 || posix_spawn(&pid, argv[1], NULL, NULL, argv+1, environ)) return 1;
    if (wait4(pid, &status, 0, &usage) != pid || status) return 1;
    printf("%ld %ld\n", 1000000L * (usage.ru_utime.tv_sec + usage.ru_stime.tv_sec)
        + usage.ru_utime.tv_usec + usage.ru_stime.tv_usec, usage.ru_maxrss);
}
"""


def sample(path, seed):
    output = subprocess.check_output(["./meter", path, str(seed)], timeout=120)
    value, cpu, rss = map(int, output.split())
    return value, cpu / 1000, rss


def benchmark(compiler, remelt, name, kernel, wrapper, bridge):
    def run(*args):
        subprocess.run(args, check=True)

    Path("main.c").write_text(MAIN)
    Path("kernel.c").write_text("#include <stdint.h>\n" + kernel)
    Path("probe.c").write_text('#include "kernel.c"\n' + wrapper)
    run("clang", "-O3", "-c", "main.c")
    run("clang", "-O3", "-ffunction-sections", "-c", "probe.c", "-o", "native.o")
    run("clang", "-O1", "-S", "-emit-llvm", "kernel.c", "-o", "input.ll")
    code = subprocess.check_output([compiler, "input.ll", name], text=True)
    Path("guest.rs").write_text(code + bridge)
    run("rustc", "--edition=2024", "-O", "-Funsafe-code", "-Dwarnings",
        "--crate-type=lib", "--emit=obj", "-Cpanic=abort", "-Ccodegen-units=1",
        "guest.rs", "-o", "raw.o")
    # Bind just the trusted extern "C" wrapper, never a Rust ABI entry.
    symbols = subprocess.check_output(["nm", "-g", "--defined-only", "raw.o"], text=True)
    matches = [line.split()[-1] for line in symbols.splitlines()
               if " T " in line and "kernel_probe" in line]
    if len(matches) != 1:
        sys.exit("expected a unique kernel_probe wrapper")
    run("objcopy", "--redefine-sym", matches[0]+"=kernel_probe", "raw.o", "guest.o")
    samples = {"native": [], "guest": []}
    for label in samples:
        run("clang", "-O3", "-fuse-ld=mold", "-s", "-Wl,--gc-sections",
            "main.o", label+".o", "-o", label)
    # Keep a normal Rust executable in the same comparison. It uses the
    # full generator and owns its main, argument parsing and stdout.
    standalone = subprocess.check_output([remelt, "emit", "input.ll", "--opt"], text=True)
    Path("standalone.rs").write_text(standalone + bridge + """
fn main() {
    let seed: u32 = std::env::args().nth(1).unwrap().parse().unwrap();
    println!("{}", kernel_probe(seed));
}
""")
    run("rustc", "--edition=2024", "-O", "-Funsafe-code", "-Dwarnings",
        "-Clink-arg=-fuse-ld=mold", "-Cstrip=symbols", "standalone.rs")
    samples["standalone"] = []
    order = list(samples)
    for i in range(18):
        answers = set()
        for label in order:
            answer, cpu, rss = sample("./"+label, 13+i)
            answers.add(answer)
            samples[label].append((cpu, rss))
        order.append(order.pop(0))
        if len(answers) != 1 or answers.pop() > 0xffffffff:
            sys.exit("checksum mismatch or guest trap")
    for label, values in samples.items():
        cpu, rss = zip(*values)
        print(name, label, "CPU ms min/median/max",
              *(round(x, 3) for x in (min(cpu), median(cpu), max(cpu))),
              "peak KiB", max(rss), "bytes", Path(label).stat().st_size)


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.platform != "linux" or sys.byteorder != "little":
        sys.exit("usage: bench-core.py EMIT_CORE REMELT (little-endian Linux)")
    binary, remelt = (Path(x).resolve() for x in sys.argv[1:])
    with tempfile.TemporaryDirectory() as tmp:
        os.chdir(tmp)
        Path("meter.c").write_text(METER)
        subprocess.run(["clang", "-O3", "-fuse-ld=mold", "meter.c", "-o", "meter"], check=True)
        for key, parts in CASES.items():
            benchmark(binary, remelt, key, *parts)
