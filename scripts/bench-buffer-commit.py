"""Compare two trusted source directories, including staging and commit."""
from pathlib import Path
import resource
from statistics import median
import subprocess
import sys
import tempfile

DRIVER = r"""
pub fn exercise(bytes: &mut [u8], fallback: bool) {
    let n = bytes.len() as u64;
    for i in 0..2048u64 {
        let at = (i * 31) % (n - 7);
        with_buffer(std::hint::black_box(bytes), &[at], 2*n + 1, |m,args| {
            let addr = args[0] + args[1];
            let word = m.load(addr, 64)?;
            m.store(addr, 64, word ^ 0xff)?;
            if fallback {
                let tmp = m.alloc(1)?;
                m.copy(addr, tmp, 1, false)?;
                assert_eq!(m.load(addr, 8), Err("uninitialized byte"));
                m.store(addr, 8, word ^ 0xff)?;
            }
            Ok(0)
        }).unwrap();
    }
}
"""
MAIN = r"""
#![forbid(unsafe_code)]
#![allow(dead_code)]
mod before;
mod after;
fn main() {
    let mut bytes: Vec<u8> = (0..16416).map(|i| (i*17) as u8).collect();
    let fallback = std::env::args().nth(2).unwrap() == "fallback";
    match std::env::args().nth(1).unwrap().as_str() {
        "before" => before::exercise(&mut bytes, fallback),
        "after" => after::exercise(&mut bytes, fallback),
        _ => panic!("unknown source"),
    }
    std::io::Write::write_all(&mut std::io::stdout(), &bytes).unwrap();
}
"""


def cpu():
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return (r.ru_utime + r.ru_stime) * 1e6


if len(sys.argv) != 3:
    sys.exit("usage: bench-buffer-commit.py BEFORE_SRC AFTER_SRC")
expected = bytearray((i * 17) & 255 for i in range(16416))
for i in range(2048):
    expected[i * 31 % (len(expected) - 7)] ^= 255
with tempfile.TemporaryDirectory() as directory:
    root = Path(directory)
    names = ["before", "after"]
    for name, source in zip(names, sys.argv[1:]):
        parts = [(Path(source) / f"{part}.rs").read_text()
                 for part in ("runtime", "buffer_position", "buffer")]
        (root / f"{name}.rs").write_text("\n".join(parts + [DRIVER]))
    (root / "bench.rs").write_text(MAIN)
    subprocess.run(["rustc", "--edition=2024", "-O", "-Cpanic=abort", "-Ccodegen-units=1",
                    "-Clink-arg=-fuse-ld=mold", "bench.rs"], cwd=root, check=True)
    for mode in ["initialized", "fallback"]:
        samples = {name: [] for name in names}
        for i in range(8):
            for name in names[::(-1)**i]:
                t = cpu()
                data = subprocess.check_output([root / "bench", name, mode], timeout=120)
                samples[name].append((cpu() - t) / 2048)
                if data != expected:
                    sys.exit("output mismatch")
        for name, row in samples.items():
            print(mode, name, "CPU us per call min/median/max",
                  *(round(x, 3) for x in (min(row), median(row), max(row))), flush=True)
