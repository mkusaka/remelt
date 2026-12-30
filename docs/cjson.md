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
