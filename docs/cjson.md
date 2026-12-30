# cJSON tree operations

Run [the comparison](../scripts/compat-cjson.sh) with Clang and LLVM 19,
mold and Rust 2024 on x86-64 Linux. The script verifies the archive
digest before extraction. Set `CJSON_ARCHIVE` for offline use.

```bash
for mode in --interpret --whole --opt; do
    bash scripts/compat-cjson.sh "$mode"
done
```

The native oracle links the client with upstream cJSON 1.7.19. The
translation uses unedited C sources compiled separately at -O2, joined
with llvm-link without internalization or dead function elimination. Remelt consumes that IR verbatim.
At -O2 the test exercises a 102-function module with the default heap policy.

The client creates an object with an array, appends 1 to 20 string
nodes, deep-copies the tree, destroys the original, finds the copied
array with a mixed-case key, reads its length and folds every byte of the middle string
into the result before deleting the copy. The 128 inputs include empty
strings and non-ASCII bytes. Each configuration compares results to
native C and checks the original input bytes. The version string is checked against native C.

The second path calls cJSON_ParseWithOpts with a required end of input,
then compares rejection or a recursive checksum of node types, keys,
strings, integer values and the two halves of each double representation.
The oracle runs 29 hand-written examples and all 11 files from
tests/inputs/test1 through test11, checking the expected rejection of
test6. This includes escaped surrogate pairs, nested arrays, duplicate
keys, malformed exponents and trailing garbage. A matching checksum does
not prove tree equality. A separate call reparses each input
and compares every byte of cJSON_PrintUnformatted output, its terminating
zero and untouched bytes in the 8 KiB client buffer. Invalid inputs must
return the same failure code without modifying the buffer. The client
does not exercise all entry points or alternate host hooks.

With Clang 19 on Linux x86-64, the two interpreter modes matched the
oracle at all six levels (`CJSON_OPT=0`, `1`, `2`, `3`, `s`, `z`).
The linked modules contained 126, 102, 102, 102, 104 and 109 functions
respectively. Both standalone translations were also compared at -O2.
The local Ohm runs used 16 codegen units and one backend job to limit
peak compiler memory. The CI script uses stable rustc's normal scheduler.

## Upstream Unity suites

[The Unity runner](../scripts/compat-cjson-unity.sh) builds 21 test
executables from the same pinned cJSON release. The test sources include
cJSON.c directly. Each suite retains the upstream entry point (renamed
with a compiler definition), setup and assertions. A wrapper checks both
the exit code and Unity's failure counter, then reports the number of
tests and ignores. The script compares those counts with a native build
and an explicit expectation for each suite. The 162 registered cases
include one explicit upstream ignore in print_number. The parse_hex4
case loops over 65,536 numbers in both letter cases.

Run with `--interpret` for both interpreter modes or `--verify` to also
compile and execute both generated programs. The build requires matching
Clang, llvm-link and opt. It internalizes everything except the wrapper
and removes unreachable code before passing the resulting IR unchanged
to Remelt and the native backend. This differs from the full-module test
above. In particular it removes shared test helpers requiring file I/O.

Unity uses its return-based configuration instead of setjmp, with console
output disabled. The README examples use a test-only header to suppress
printf and fprintf diagnostics. No host stdout or stderr is imported.
The misc_tests target configures CJSON_NESTING_LIMIT and CJSON_CIRCULAR_LIMIT
to 16 for both backends. The default 1,000 and 10,000 exceed the guest
call budget in that suite. The test does not cover those default limits. The three cJSON Utils
suites also link the separate cJSON_Utils.c translation unit. Their
nine Unity entries include JSON Pointer operations, sorting, merge
patches and the upstream JSON Patch fixtures. Individual disabled
examples skipped inside a test are not separate Unity ignores.

For parse_examples and json_patch_tests the runner embeds the pinned
input and expected files plus the three JSON Patch fixture files in the C test executable. It implements just the read-only
open, seek, tell, whole-file read and close sequence used by common.h,
and the two input path formats used by parse_examples. The original
tests compare formatted JSON with the upstream expected files.
No guest pathname is forwarded to the host.
