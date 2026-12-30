"""Compare parser and emission costs on identical LLVM assembly on Linux."""
import argparse
import hashlib
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time


def measure(args):
    start = time.perf_counter_ns()
    pid = os.posix_spawn(args[0], args, os.environ)
    _, status, usage = os.wait4(pid, 0)
    elapsed = (time.perf_counter_ns() - start) / 1e6
    if os.waitstatus_to_exitcode(status):
        raise SystemExit("translation failed")
    return elapsed, 1000 * (usage.ru_utime + usage.ru_stime), usage.ru_maxrss


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("module", type=Path)
    parser.add_argument("--pairs", type=int, default=12)
    options = parser.parse_args()
    if options.pairs < 2 or options.pairs % 2 or not sys.platform.startswith("linux"):
        parser.error("requires Linux and a positive even number of pairs")
    module = options.module.resolve(strict=True)
    compilers = [str(p.resolve(strict=True)) for p in (options.baseline, options.candidate)]
    subprocess.run(["llvm-as", str(module), "-o", os.devnull], check=True)
    print("Input bytes", module.stat().st_size)
    with tempfile.TemporaryDirectory() as work:
        for mode in ("check", "emit"):
            rows = [[], []]
            digest = None
            for pair in range(-1, options.pairs):
                for i in (pair % 2, 1 - pair % 2):
                    args = [compilers[i], mode, str(module)]
                    output = Path(work) / "out.rs"
                    if mode == "emit":
                        args.extend(["--opt", "-o", str(output)])
                    metrics = measure(args)
                    if mode == "emit":
                        actual = hashlib.sha256(output.read_bytes()).hexdigest()
                        if digest is not None and digest != actual:
                            raise SystemExit("generated Rust changed")
                        digest = actual
                        output.unlink()
                    if pair >= 0:
                        rows[i].append(metrics)
            for name, samples in zip(("baseline", "candidate"), rows):
                wall, cpu, rss = zip(*samples)
                print(mode, name, f"median wall {statistics.median(wall):.3f} ms",
                      f"median CPU {statistics.median(cpu):.3f} ms", f"peak RSS {max(rss)} KiB")
            if digest:
                print("Output SHA-256", digest)


if __name__ == "__main__":
    main()
