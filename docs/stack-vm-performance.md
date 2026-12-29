# Stack interpreter translation profile

Run the optional Linux experiment from the repository root with Python
3.9+ and the [stack VM prerequisites](compat-stack-vm.md).

```sh
bash scripts/profile-stack-vm.sh
STACK_VM_SRC=/path/to/simple-virtual-machine-C/src bash scripts/profile-stack-vm.sh
```

The second form uses a local checkout. Both invoke the existing compatibility
script, including its source digests, native reference and final 1,826 guest
program checks. The profiler builds Remelt in release mode first using the
selected Cargo frontend. Temporary launchers measure the two emission
commands and the final rustc invocation. No changes to the ordinary CI path
or generated Rust are required.

Each timed stage runs three fresh processes with distinct output paths.
The table reports median elapsed time, the highest Linux wait4 peak RSS and
the size of the final artifact. Translation throughput divides textual
LLVM input bytes by elapsed time, in decimal MB/s. This includes startup,
parsing, any requested optimization and writing source. It excludes
downloading and compiling the upstream C, LLVM linking, building Remelt
and executing the test programs.

The executable contains **both** generated modules, the Rust standard
library code selected by the linker and the comparison driver. Its size
is the on-disk size before stripping. Compilation time covers both modules
and linking. Neither number isolates a single interpreter.

## Local measurement

Linux x86-64, LLVM 19.1.7, Ohm 1.100.0-18 and mold 2.37.1. Input was
13,949 bytes of LLVM assembly, compiled from the locally cached pinned
sources. The resulting executable passed 913 native comparisons per mode.

| Stage | Median elapsed | Peak RSS | Output bytes | Input MB/s |
| --- | ---: | ---: | ---: | ---: |
| Default translation | 4.46 ms | 9,984 KiB | 34,060 | 3.128 |
| Translation with --opt | 34.61 ms | 9,728 KiB | 34,060 | 0.403 |
| rustc -O and mold | 12,770.36 ms | 192,148 KiB | 534,080 | — |

A separate check of the same input produced byte-identical source with
both Remelt modes. The profile includes process launch overhead. During
the session, one-minute load averages ranged from roughly 24 to 41 on
a host reporting nine processors. The elapsed-time gap does not establish
a repeatable optimization cost. The main cost observed here was compiling
the combined Rust consumer. Cache unchanged generated files before
investigating smaller translation costs.
