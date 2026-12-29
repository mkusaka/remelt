#!/usr/bin/env bash
# Opt-in Linux measurement around the real compatibility experiment.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --locked --offline --bin remelt
export VM_COMPILER
VM_COMPILER=$(realpath "${CARGO_TARGET_DIR:-target}/release/remelt")
export VM_RUSTC
VM_RUSTC=$(command -v rustc)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cat > "$work/measure" <<'PY'
#!/usr/bin/env python3
import os
import statistics
import sys
import time
from pathlib import Path

if not sys.platform.startswith("linux"):
    sys.exit("Requires Linux wait4 RSS units")
rust = Path(sys.argv[0]).name == "rustc"
tool = os.environ["VM_RUSTC" if rust else "VM_COMPILER"]
args = sys.argv[1:]
out_index = args.index("-o") + 1
output = Path(args[out_index])
expected = {"check"} if rust else {"plain.rs", "optimized.rs"}
if str(output) not in expected:
    sys.exit("Unexpected compatibility command")
size = Path("interpreter.ll").stat().st_size
times, peaks, sizes = [], [], []
for i in range(3):
    # Keep the last output for the downstream compile and native comparison.
    path = output if i == 2 else output.with_name(f"trial{i}_{output.name}")
    args[out_index] = str(path)
    start = time.perf_counter_ns()
    pid = os.posix_spawn(tool, [tool, *args], os.environ)
    _, status, usage = os.wait4(pid, 0)
    elapsed = (time.perf_counter_ns() - start) / 1e9
    if status:
        sys.exit(f"{output} build failed")
    times.append(elapsed)
    peaks.append(usage.ru_maxrss)
    sizes.append(path.stat().st_size)
median = statistics.median(times)
print(f"{output}: median {median*1000:.2f} ms, max RSS {max(peaks)} KiB, "
      f"size {sizes[-1]} bytes")
if not rust:
    print(f"{size} input bytes, {size/median/1_000_000:.3f} MB/s")
PY
chmod +x "$work/measure"
ln -s measure "$work/rustc"
PATH="$work:$PATH" REMELT="$work/measure" bash scripts/compat-stack-vm.sh
