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
with llvm-link and reduced with LLVM internalize and globaldce, keeping
the client as the entry point. Remelt consumes that IR verbatim.
The test exercises a 17-function module with the default heap policy.

The client creates an object with an array, appends 1 to 20 string
nodes, deep-copies the tree, destroys the original, finds the copied
array by key, reads its length and folds every byte of the middle string
into the result before deleting the copy. The 128 inputs include empty
strings and non-ASCII bytes. Each configuration compares results to
native C and checks the original input bytes. This exercises the C
string API without assuming UTF-8 validation. The test does not cover
text parsing, printing, alternate host hooks or the entire cJSON API.
