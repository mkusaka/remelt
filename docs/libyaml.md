# In-memory libyaml compatibility

Run [the differential test](../scripts/compat-libyaml.sh) on x86-64 Linux
with Clang, llvm-link and opt from LLVM 19, mold, Cargo and rustc.

```sh
scripts/compat-libyaml.sh --interpret
scripts/compat-libyaml.sh --whole
scripts/compat-libyaml.sh --opt
```

Set `LIBYAML_ARCHIVE` to a local copy of the GitHub 0.2.5 source archive
to skip the download. The script checks the same SHA-256 in either case.
Set `CLANG`, `LLVM_LINK` and `OPT` to select versioned tools.

The test compiles all eight unchanged C sources and a small client at
`-O2 -DNDEBUG` with the release version definitions. LLVM internalization
and global dead code elimination retain the functions reachable from
the two client entry points. Both use `yaml_parser_set_input_string`.
They release every token or event and destroy the parser. This covers
the scanner and event parser. The full library still requires file I/O
such as `fread`, which is unavailable inside the guest.

A separate native build from C supplies the oracle. Each run compares
the ordered token or event kinds, every scalar length and value byte,
and the final parser error code. It also checks the original input and
the unused output space for writes. The nine release examples and nine
additional inputs cover anchors, multiple documents, escaped strings,
empty input, UTF-8, both UTF-16 byte orders, a malformed byte and an
incomplete flow sequence. The comparison omits metadata such as source
positions, style, anchor names and tags.

Interpreter mode runs before and after the optimization passes. The two
other modes compile and run standalone Rust generated from the same IR.
