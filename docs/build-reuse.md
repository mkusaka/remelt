# Verified generated-source reuse

For a trusted project with one writer, make [the helper](../scripts/reuse-generated.sh)
a prerequisite of the downstream build. Use a private generated-source
directory and a trusted translator. The following example assumes
`src/generated.rs` is an owned build output and the application declares
`mod generated;`.

```sh
bash scripts/reuse-generated.sh input.ll src/generated.rs &&
    cargo build --locked --offline --release
```

The helper uses `remelt` from PATH or the executable named by `REMELT`.
It always requests optimized Rust. An absent output is created with
Remelt's exclusive-write behavior. For an existing regular file,
`--check-output` regenerates source in memory and compares every byte.
A match preserves the inode and modification time. An invalid input,
mismatch, symlink or I/O error stops the build. Existing files are never
overwritten. After an intentional change, inspect the mismatch and move
the stale generated file aside before rerunning the command.

This approach has no shared or persistent lookup cache. The ordinary
generated file and Cargo's build directory remain within the project.
It still performs translation on every run. Do not use it with untrusted
workspaces, concurrently modified files or attacker-controlled build
artifacts. A byte comparison does not authenticate a compiler or protect
a subsequent file open from a racing writer.

## Regression and measurement

Run `python3 scripts/test-reuse.py` on Linux with Python 3.9+, mold and
the selected Rust toolchain. To test an existing translator set `REMELT`
to its file path. The script creates a temporary offline application and
checks Cargo's JSON `compiler-artifact.fresh` result for the consumer.
It independently compares generated contents to a new emission, checks
source and executable identity and timestamps, rejects a same-length stale
file, tests a symlink and invalid input, and checks the executable's result
changes from 5050 to 5051 after explicit regeneration.

Local x86-64 Linux sample with a release CLI, Ohm 1.100.0-18 and mold 2.37.1.

| Input or action | Source step | Cargo build | Consumer targets rebuilt |
| --- | ---: | ---: | ---: |
| Cold | 14.97 ms | 2,479.82 ms | 1 |
| Unchanged | 6.71 ms | 55.91 ms | 0 |
| Changed comment only | 5.72 ms | 25.06 ms | 0 |
| Changed initial accumulator, stale file moved aside | 7.22 ms | 806.68 ms | 1 |

The second build avoided compilation and linking of the only application
target. Cargo still ran its freshness checks. These single observations
on a shared host measure elapsed time, not an expected speedup.
