"""Compare split dispatch CPU times. Pass baseline and candidate remelt binaries."""
from pathlib import Path
import resource
from statistics import median
import subprocess
import sys
import tempfile

# The long entry forces the split backend and crosses eight group boundaries.
IR = """define i64 @sum(i64 %n) {
entry:
 br label %loop
loop:
 %i = phi i64 [ 0, %entry ], [ %next, %loop ]
 %a = phi i64 [ 0, %entry ], [ %total, %loop ]
 %next = add i64 %i, 1
 %total = add i64 %a, %next
 %more = icmp ult i64 %next, %n
 br i1 %more, label %loop, label %exit
exit:
 ret i64 %total
}
define i64 @chain(i64 %x) {
entry:
 br label %b0
""" + "".join(f"b{i}:\n br label %b{i+1}\n" for i in range(255)) + "b255:\n ret i64 %x\n}\n"

MAIN = """
fn main() {
    let n: u64 = std::env::args().nth(1).unwrap().parse().unwrap();
    if std::env::args().len() == 2 {
        assert_eq!(dispatch("sum", &[n], 6*n+2), Ok(n*(n+1)/2));
    } else {
        for i in 0..n/257 {
            assert_eq!(dispatch("chain", &[i], 257), Ok(i));
        }
    }
}
"""


def cpu():
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return r.ru_utime + r.ru_stime


if len(sys.argv) != 3:
    sys.exit("usage: bench-dispatch.py BASELINE CANDIDATE")
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    ir = root / "input.ll"
    ir.write_text(IR)
    exes = [root / "baseline", root / "candidate"]
    for compiler, exe in zip(sys.argv[1:], exes):
        code = subprocess.check_output([compiler, "emit", ir], text=True)
        if "fn step_1_8(" not in code:
            sys.exit("expected split dispatcher")
        source = exe.with_suffix(".rs")
        source.write_text(code + MAIN)
        flags = ["-C", "link-arg=-fuse-ld=mold"] if sys.platform == "linux" else []
        subprocess.run(["rustc", "--edition=2024", "-O", "-Dwarnings", *flags,
                        source, "-o", exe], check=True)
    for name, args in [("loop", []), ("chain", ["chain"])]:
        samples = {exe: [] for exe in exes}
        for i in range(5):
            for exe in exes if i % 2 == 0 else reversed(exes):
                start = cpu()
                subprocess.run([exe, "5000000", *args], check=True)
                samples[exe].append(cpu() - start)
        for exe, times in samples.items():
            print(name, exe.name, "CPU seconds", times, "median", median(times))
