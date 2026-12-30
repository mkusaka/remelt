# inih string parser

Run `scripts/compat-inih.sh --all` on x86-64 GNU/Linux with Clang,
llvm-link and opt 19, Rust and mold. Set `INIH_ARCHIVE` to an offline
copy of the r58 source archive. Its digest is checked in either case.
`INIH_OPT` selects the Clang optimization level (default 2). The modes
`--interpret`, `--whole` and `--opt` select the two interpreter runs,
ordinary generated Rust or optimized generated Rust, respectively.

The script compiles the unmodified inih parser with its default settings.
It links a client using `ini_parse_string` and runs LLVM internalization
and dead-code elimination. File and stream I/O supplied by the host are
outside this test. The parser's own string reader calls through the
stream interface. Its handler records the section, key and value of each
accepted event, including duplicate keys and continuation lines.

A native C executable runs all nine upstream INI files and six additional
inputs covering empty data, CRLF, non-ASCII bytes, whitespace, embedded NUL
and long names. Four acceptance limits per file exercise handler errors.
Each of the 60 comparisons checks the error line, accepted event count and
every byte of the input and output buffers. A separate entry copies all
384 elements of each of the C locale classification and lowercase tables.
The client compares these 2,304 bytes with glibc, including the negative
indices and EOF. Other locales and locale changes are outside the test.
