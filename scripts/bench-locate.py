"""Mixed stack/heap workload. Arguments are two trusted runtime.rs snapshots."""
from pathlib import Path
import resource
from statistics import median
import subprocess
import sys
import tempfile

RUST = r"""
#![allow(dead_code)]
#![forbid(unsafe_code)]
mod base;
mod candidate;

macro_rules! bench {
    ($module:ident) => {{
        let mut m = $module::Machine::new(10_000_000);
        let mut ids = [0; 8];
        for i in 0..8 {
            ids[i] = if i % 2 == 0 { m.alloc(64).unwrap() } else { m.heap_alloc(64,true).unwrap() };
        }
        let mut total=0;
        let ids=std::hint::black_box(ids);
        for i in 0u64..1_000_000 {
            let p=ids[(i&7) as usize]+(i>>3&15)*4;
            m.store(p,32,i).unwrap();
            total+=m.load(p,32).unwrap();
        }
        total
    }}
}

fn main() {
    let result = if std::env::args().nth(1).unwrap()=="base" {
        bench!(base)
    } else {
        bench!(candidate)
    };
    println!("{result}");
}
"""


def cpu():
    t = resource.getrusage(resource.RUSAGE_CHILDREN)
    return (t.ru_utime + t.ru_stime)*1000


if len(sys.argv) != 3:
    sys.exit("usage: bench-locate.py BEFORE_RUNTIME_RS AFTER_RUNTIME_RS")
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    samples = {"base": [], "candidate": []}
    for name, source in zip(samples, sys.argv[1:]):
        (root/(name+".rs")).write_bytes(Path(source).read_bytes())
    (root/"bench.rs").write_text(RUST)
    subprocess.run(["rustc", "--edition=2024", "-O", "-Funsafe-code", "-Clink-arg=-fuse-ld=mold",
                    "bench.rs"], cwd=root, check=True)
    for i in range(24):
        for name in list(samples)[::(-1)**i]:
            start = cpu()
            result = subprocess.check_output([root/"bench", name], timeout=120)
            samples[name].append(cpu()-start)
            if int(result) != 499999500000:
                sys.exit("unexpected load checksum")
    for name, row in samples.items():
        print(name, "CPU ms min/median/max", *(round(x, 3) for x in (min(row), median(row), max(row))))
