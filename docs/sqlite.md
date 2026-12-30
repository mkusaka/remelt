# SQLite lexical, pattern and integer operations

Run `bash scripts/compat-sqlite.sh --all` with LLVM 19 on x86-64 Linux.
The [driver](../scripts/compat-sqlite.sh) checks the SHA-256 digest of the
SQLite 3.49.1 amalgamation zip. SQLITE_ARCHIVE can point to a local copy.
The client includes the original sqlite3.c so that it can call the internal
tokenizer. It disables threading, extension loading and automatic
initialization. The selected functions do not open a database.

Clang emits bitcode for the whole translation unit without optnone.
LLVM internalization and global dead code elimination retain the client
and functions it reaches, followed by the standard optimization pipeline
(default O2). The native reference uses section garbage collection.
The driver checks the complete 512-byte buffer as well as the return code.

- 149 cases enumerate all 147 keywords and two out-of-range indices.
- 306 cases compare SQL completeness, keyword recognition and the sequence
  of token codes and byte lengths. Inputs include comments, a trigger,
  incomplete strings and UTF-8 identifiers.
- 864 cases compare GLOB, LIKE with escape, stricmp and strnicmp.
- 512 cases encode and decode unsigned 64-bit varints at every length
  from one through nine bytes. Inputs include boundaries around powers
  of two and deterministic pseudorandom values. A separate Rust encoder
  checks the native variable-length representation. The test also
  checks saturation of the 32-bit decoder and big-endian 4-byte storage.

This does not exercise query planning, VDBE execution, database files,
concurrency or the complete SQLite test suite.
