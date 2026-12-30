# Git wildmatch

Run `bash scripts/compat-git.sh --all` on x86-64 Linux with Clang 19,
llvm-link, mold, Python 3, GNU tar and the Rust toolchain. The
[driver](../scripts/compat-git.sh) checks the Git v2.49.0 archive SHA-256.
Use GIT_ARCHIVE to provide a locally cached tarball. GIT_OPT selects the
Clang optimization level for the IR, defaulting to 2.

The native and guest builds use Git's wildmatch.c, ctype.c and hex-ll.c
and a client that passes two NUL-terminated strings in one buffer. LLVM
links all four units without deleting unused functions. The Rust driver
also checks the complete buffer after each call.

The input reader parses the pinned t/t3070-wildmatch.sh table as data.
The first four expectation columns cover pathname and ordinary matching
with and without case folding. All 189 rows run in all four modes. For
the additional repeated-star example the guest uses a fixed instruction
budget. The script checks the result, without reproducing the shell
suite's wall-clock deadline. It does not invoke ls-files, create repository
entries or test filesystem pathspec behavior.

On Clang 19 the 757 calls matched both the upstream expectations and
native C in the interpreter and the standalone Rust backend, before and
after optimization. The original Git sources and fixtures stay in the
temporary build directory.
