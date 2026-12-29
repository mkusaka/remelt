# Constant field aliases in Clang C

Run `cargo test --locked --test aggregate_c` on a little-endian 64-bit
host. The fixture compiles one C translation unit at -O0 and -O2 and
passes each LLVM file unchanged to both Clang and Remelt.

| Function | Access pattern | Required -O0 promotion behavior |
| --- | --- | --- |
| `record` | Repeated accesses to disjoint byte, halfword and word fields separated by padding | Forward values and remove field loads, stores and GEPs. |
| `array` | Three adjacent halfwords with repeated writes to the middle element | Forward each element independently. |
| `overlap` | Two halfwords followed by writes to individual bytes and full halfword reads | Leave the entire function unchanged during promotion. |
| `update` | Read and modify the caller's packet, including one byte of the word field | Retain checked guest accesses and commit bytes only on success. |

A private-only translation unit separately requires full elimination of
the local storage and the guest machine. In the mixed unit, removing any
stack allocation would change subsequent allocation IDs visible across
persistent calls. The optimizer therefore keeps allocation events even
after replacing the accesses to the first two locals. An earlier test
assumed the same allocation elimination for both units. That expectation
was invalid once allocation identity became observable across calls.

Each of the 65,536 byte pairs has a 28-byte native result consisting of
four return words and all twelve bytes of the caller's packet. The C driver
initializes every byte, including padding. The two native tables must agree.
Both the interpreter and compiled Rust must reproduce these results with
and without optimization. This checks 2,097,152 successful calls at exact
fuel and as many one-unit-short calls. The latter must fail without
committing the staged packet. A separate short-buffer case checks rollback
on a guest bounds trap.

The caller's initial packet is fixed. The finite input domain applies to
the two byte arguments. This comparison does not cover arbitrary starting
memory, nonstandard target layouts or aliases hidden by external calls.
Narrow writes overlapping an earlier wider store remain a conservative
fallback. Reconstructing the wider value would need additional instructions
and a separate fuel accounting argument.

The complete matrix passed in both debug and release test profiles using
Clang 19.1.7, Ohm 1.100.0-18 and mold 2.37.1 on Linux x86-64.
