# Compiling the complete LZ4 module at Clang -O0

This is a scale check for the [LZ4 round-trip experiment](lz4-roundtrip.md).
The unoptimized C translation unit contains 69 functions. The two buffer
adapters bring the total to 71. No LLVM function extraction or dead-code
elimination reduced that module before emission. The resulting Rust uses
384 internal step helpers to bound the size of individual compiler bodies.
Only compression and decompression through the two adapters are exercised.

## Reproduction

Use the same upstream revision and digest checks as
[`compat-lz4-roundtrip.sh`](../scripts/compat-lz4-roundtrip.sh).
Run from the repository root with Bash, Clang 19.1.7, Ohm 1.100.0-18
and mold 2.37.1 on x86-64 Linux. Set `LZ4_DIR` to a trusted local directory
containing both pinned source files to avoid downloads.

The following Bash subshell applies the measured compiler settings to the
generated consumer. It leaves the Remelt build and the checked-in script
unchanged. The first invocation uses the script's default emission policy.
The second creates a disposable script copy to enable Remelt optimization
while retaining the entire module.

```bash
(
    set -eu
    export LZ4_OPT=0
    rustc() {
        MALLOC_ARENA_MAX=2 command rustc "$@" -C panic=abort -C codegen-units=1
    }
    export -f rustc
    bash scripts/compat-lz4-roundtrip.sh --whole

    copy=$(mktemp scripts/lz4-opt.XXXXXXXX)
    trap 'rm -f "$copy"' EXIT
    sed 's/emit module.ll -o whole.rs/emit module.ll --opt -o whole.rs/' \
        scripts/compat-lz4-roundtrip.sh > "$copy"
    grep -q 'emit module.ll --opt -o whole.rs' "$copy"
    bash "$copy" --whole
)
```

The `--opt` run used a previously generated Clang -O0 module, the same
appended LLVM adapters, and a standalone version of the comparison loop
inside `main`. The current script calls this loop through a helper. The
recipe reproduces the workload and compiler options. Exact file sizes
can vary with the harness and toolchain.

## Local measurements

The monitored builds used Ohm rustc with the script's 2024 edition,
warnings denied, mold, one codegen unit, abort-on-panic and no Rust
optimization. Abort-on-panic does not change guest traps returned as
`Result`. The monitor checked rustc RSS and host memory every 200 ms,
with a stop at 2,750 MiB RSS or when rustc exceeded 650 MiB and host
available memory fell below 750 MiB. These were local safety margins.
The example above does not install a watchdog.

The input and oracle outputs matched by SHA-256 across the two runs.
A direct byte comparison of the Rust libraries before appending the test
driver found identical content. Each contained 125,087 lines and 3,810,810
bytes. This equality is specific to this module and translator revision.

| Item | SHA-256 |
| --- | --- |
| Clang -O0 IR including both adapters | `30ca1536f9ee0271a8dc47166f638c610280c79b5c988e494b9e8f57ca4ea5db` |
| Native test records | `c22b2d8e4c33c4e113239f1eb1ed7243cada04f56cb138b7721db11f1f2a3deb` |
| Rust before appending the driver | `8e4c7690a6ed532e4bd2e40c18763309569e8cbe43f21ae3d05de4e61f5d846b` |

The timings cover compilation and linking of the generated source with
the comparison driver. Peak RSS comes from Linux child resource usage.
The host was shared with other builds, so elapsed times are observations
from individual runs and cannot establish a performance difference.

| Remelt mode | Rust with driver, bytes | rustc seconds | Peak RSS, KiB | Executable bytes | Native round trips |
| --- | ---: | ---: | ---: | ---: | ---: |
| Default, exact --whole script | 3,812,203 | 494.15 | 1,857,824 | 25,764,256 | 57/57 |
| --opt, standalone driver | 3,812,092 | 534.31 | 1,859,396 | 25,763,616 | 57/57 |

Both runs checked the compressed length, exact compressed bytes, preserved
source, decoded length and decoded contents. Neither reached the watchdog
limit. Budget extra memory for the linker and surrounding jobs. The
measurements support retaining 32-block grouping for this case. They do
not establish bounds for larger translation units or optimized Rust builds.
