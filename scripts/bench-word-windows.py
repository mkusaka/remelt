"""Compare trusted runtime snapshots on a moving, frequently unaligned byte window."""
from pathlib import Path
from statistics import median
import resource
import subprocess
import sys
import tempfile

BENCH = r"""
#![forbid(unsafe_code)]
#![allow(dead_code)]
mod before;
mod after;

macro_rules! exercise {
    ($module:ident, $dense:expr) => {{
        let mut m = $module::Machine::new(8192);
        let p = if $dense {
            m.alloc_buffer(&[0u8; 4096]).unwrap()
        } else {
            let p = m.alloc(4096).unwrap();
            m.fill(p,0,4096).unwrap();
            p
        };
        let mut sum = 0u64;
        for i in 0..1_000_000u64 {
            let width = std::hint::black_box(8u32 << ((i >> 4) & 3));
            let address = p + ((i * 31) & 2047);
            let x = m.load(address, width).unwrap();
            let y = x.wrapping_add(i);
            m.store(address,width,y).unwrap();
            sum = sum.wrapping_add(x);
        }
        sum
    }};
}
fn main() {
    let dense = std::env::args().nth(2).unwrap() == "dense";
    let sum = if std::env::args().nth(1).unwrap() == "before" {
        exercise!(before,dense)
    } else {
        exercise!(after,dense)
    };
    println!("{sum}");
}
"""


def cpu():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return (usage.ru_utime + usage.ru_stime) * 1000


if len(sys.argv) != 3:
    sys.exit("usage: bench-word-windows.py BEFORE_RUNTIME_RS AFTER_RUNTIME_RS")
with tempfile.TemporaryDirectory() as directory:
    root = Path(directory)
    names = ["before", "after"]
    for name, source in zip(names, sys.argv[1:]):
        (root / (name + ".rs")).write_bytes(Path(source).read_bytes())
    (root / "bench.rs").write_text(BENCH)
    subprocess.run(["rustc", "--edition=2024", "-O", "-Cpanic=abort", "-Ccodegen-units=1",
                    "-Clink-arg=-fuse-ld=mold", "bench.rs"], cwd=root, check=True)
    expected = None
    for mode in ["dense", "tracked"]:
        samples = {name: [] for name in names}
        for i in range(16):
            for name in names[::(-1)**i]:
                t = cpu()
                value = subprocess.check_output([root / "bench", name, mode], timeout=120)
                samples[name].append(cpu() - t)
                if expected is None:
                    expected = int(value)
                if int(value) != expected:
                    sys.exit("checksum mismatch")
        for name, row in samples.items():
            print(mode, name, "CPU ms min/median/max",
                  *(round(x, 3) for x in (min(row), median(row), max(row))), flush=True)
