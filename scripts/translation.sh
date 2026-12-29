#!/usr/bin/env bash
# Linux, Python 3.9+ and an active Rust toolchain are required.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --locked --release --bin remelt
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/release/remelt")
python3 - "$remelt" <<'PY'
import os
import statistics
import sys
import tempfile
import time
from pathlib import Path


def function(i):
    lines = [f"define i32 @mix_{i}(i32 %x) {{", "entry:"]
    previous = "%x"
    for j in range(12):
        op = ("xor", "mul", "add")[j % 3]
        lines.append(f"  %r{j} = {op} i32 {previous}, {2*(i*12+j)+1}")
        previous = f"%r{j}"
    lines.extend([
        "  %test = icmp slt i32 %r11, 0",
        "  br i1 %test, label %neg, label %pos",
        "neg:",
        "  %a = sub i32 0, %r11",
        "  br label %join",
        "pos:",
        "  %b = lshr i32 %r11, 1",
        "  br label %join",
        "join:",
        "  %result = phi i32 [ %a, %neg ], [ %b, %pos ]",
        "  ret i32 %result",
        "}",
    ])
    return "\n".join(lines) + "\n"


def measure(label, command, output):
    times, peaks = [], []
    for _ in range(3):
        output.unlink(missing_ok=True)
        start = time.perf_counter_ns()
        pid = os.posix_spawnp(command[0], command, os.environ)
        _, status, usage = os.wait4(pid, 0)
        duration = time.perf_counter_ns() - start
        if os.waitstatus_to_exitcode(status) != 0:
            sys.exit(f"{label} failed")
        times.append(duration / 1e6)
        peaks.append(usage.ru_maxrss)
    print(f"{label}: median {statistics.median(times):.2f} ms, "
          f"max RSS {max(peaks)} KiB, output {output.stat().st_size} bytes")


if not sys.platform.startswith("linux"):
    sys.exit("Linux required for wait4 RSS units")
with tempfile.TemporaryDirectory() as tmp:
    os.chdir(tmp)
    ir = Path("mix.ll")
    ir.write_text("".join(function(i) for i in range(32)), encoding="ascii")
    print(f"Input: 32 functions, 128 blocks, 640 instructions, {ir.stat().st_size} bytes")
    measure("remelt", [sys.argv[1], "emit", str(ir), "--opt", "-o", "mix.rs"], Path("mix.rs"))
    measure("rustc", ["rustc", "--edition=2024", "--crate-type=lib", "-O",
                      "-C", "link-arg=-fuse-ld=mold", "mix.rs", "-o", "libmix.rlib"],
            Path("libmix.rlib"))
PY
