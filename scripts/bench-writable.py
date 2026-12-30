"""Compare writable global installation and copying against a Git baseline."""
from pathlib import Path
import os
import statistics
import subprocess
import sys
import tempfile

SOURCE = r"""
#![forbid(unsafe_code)]
#![allow(dead_code)]
use std::hint::black_box;
mod baseline { include!("baseline.rs"); }
mod candidate { include!("candidate.rs"); }

macro_rules! run {
    ($runtime:ident, $data:expr, $width:expr, $copies:expr, $loops:expr) => {{
        let base = 0xc000_0000_0000_0000;
        for _ in 0..$loops {
            let mut m = $runtime::Machine::new(u64::MAX);
            m.install_writable(0, black_box($data)).unwrap();
            if $copies != 0 {
                let p = m.alloc($width).unwrap();
                m.fill(p, 91, $width).unwrap();
                for _ in 0..$copies {
                    m.copy(base, p, black_box($width), false).unwrap();
                }
                assert_eq!(m.load(base, 8), Ok(91));
                assert_eq!(m.load(base + $width - 1, 8), Ok(91));
            } else {
                assert_eq!(m.load(base, 8), Ok(123));
            }
            black_box(m);
        }
    }}
}

fn main() {
    let args: Vec<u64> = std::env::args().skip(1).map(|x| x.parse().unwrap()).collect();
    let [variant, size, width, copies, loops] = args[..] else { panic!() };
    let data = vec![123; size as usize];
    match variant {
        0 => run!(baseline, &data, width, copies, loops),
        1 => run!(candidate, &data, width, copies, loops),
        _ => panic!(),
    }
}
"""

def measure(binary, variant, case):
    pid = os.posix_spawn(str(binary), [str(binary), str(variant), *map(str, case)], os.environ)
    _, status, usage = os.wait4(pid, 0)
    if status:
        raise RuntimeError((variant, case, status))
    return (usage.ru_utime + usage.ru_stime) * 1e9 / case[-1]


def main(baseline):
    runtime = Path("src/runtime.rs")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "baseline.rs").write_bytes(
            subprocess.check_output(["git", "show", f"{baseline}:{runtime}"]))
        (root / "candidate.rs").write_bytes(runtime.read_bytes())
        (root / "bench.rs").write_text(SOURCE)
        binary = root / "bench"
        subprocess.run(["rustc", "--edition=2024", "-O", "-C", "link-arg=-fuse-ld=mold",
                        "bench.rs", "-o", "bench"], cwd=root, check=True)
        for case in [(64, 0, 0, 200000), (65536, 0, 0, 6000),
                     (64, 8, 1, 100000), (65536, 8, 1, 6000),
                     (64, 8, 1000, 1500), (65536, 8, 1000, 1500),
                     (65536, 64, 1, 3000), (65536, 64, 1000, 1000)]:
            rows = []
            for i in range(16):
                first = i % 2
                pair = {v: measure(binary, v, case) for v in [first, 1 - first]}
                rows.append((pair[0], pair[1], pair[1] / pair[0]))
            print(*case, *(f"{statistics.median(col):.3f}" for col in zip(*rows)),
                  flush=True)


if __name__ == "__main__":
    main(sys.argv[1])
