"""Measure host-to-guest staging with both implementations in one executable."""
from pathlib import Path
import os
import resource
import statistics
import subprocess
import tempfile

DRIVER = r"""
#![forbid(unsafe_code)]
#![allow(dead_code)]
use std::hint::black_box;
include!("runtime.rs");

#[inline(never)]
fn stage(input: &[u8], direct: bool) -> u64 {
    let mut machine = Machine::new(input.len() as u64);
    machine.charge(input.len() as u64).unwrap();
    let p = if direct {
        machine.alloc_buffer(input).unwrap()
    } else {
        let ptr = machine.alloc(input.len() as u64).unwrap();
        for (slot, &b) in machine.access(ptr, input.len()).unwrap().iter_mut().zip(input) {
            *slot = Some(b);
        }
        ptr
    };
    black_box(&machine);
    machine.load(p + input.len() as u64 - 1, 8).unwrap()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let n: usize = args.next().unwrap().parse().unwrap();
    let direct = args.next().unwrap() == "direct";
    let input: Vec<u8> = (0..n).map(|i| (i*37) as u8).collect();
    let mut result = 0u64;
    for _ in 0..(64*1024*1024/n) {
        result += stage(black_box(&input), direct);
    }
    println!("{result}");
}
"""


def cpu():
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return r.ru_utime + r.ru_stime


def run():
    if hasattr(os, "sched_getaffinity"):
        os.sched_setaffinity(0, {min(os.sched_getaffinity(0))})
    with tempfile.TemporaryDirectory() as work:
        root = Path(__file__).resolve().parents[1]
        (Path(work)/"runtime.rs").write_bytes((root/"src/runtime.rs").read_bytes())
        (Path(work)/"driver.rs").write_text(DRIVER)
        subprocess.run(["rustc", "--edition=2024", "-O", "-Ccodegen-units=1",
                        "-Clink-arg=-fuse-ld=mold", "driver.rs"], cwd=work, check=True)
        for size in [4096, 65536, 1048576]:
            times = {"allocate_then_copy": [], "direct": []}
            expected = ((size-1)*37 % 256) * (64*1024*1024//size)
            for trial in range(10):
                for mode in list(times)[::(-1 if trial % 2 else 1)]:
                    start = cpu()
                    result = subprocess.check_output(["./driver", str(size), mode], cwd=work)
                    elapsed = (cpu()-start)*1000
                    if int(result) != expected:
                        raise ValueError((mode, size, result))
                    if trial:
                        times[mode].append(elapsed)
            for mode, values in times.items():
                print(size, mode, "CPU ms min/median/max",
                      *(round(f(values),3) for f in [min, statistics.median, max]))


if __name__ == "__main__":
    run()
