# Fixed integer vector lowering

The frontend represents each fixed vector as a list of scalar operands. It
checks the original SSA definition, lane type, count and dominance before
returning a module. The interpreter and generated Rust then share the scalar
instruction set. This expands the accepted inputs without requiring unsafe
intrinsics or a specific host SIMD extension. Hardware vectorization is up
to the Rust compiler.

| Operation | Accepted forms |
| --- | --- |
| Shape | 1 through 16 lanes of i8, i16, i32 or i64 |
| Values | Earlier vector registers, `zeroinitializer`, typed integer lists |
| `insertelement`, `extractelement` | In-range constant integer index |
| `shufflevector` | Equal input shapes and a constant i32 mask, including splats and changes of lane count |
| Binary | Unflagged add, sub, mul, and, or, xor |
| Intrinsics | `llvm.uadd.sat.vNiW` and `llvm.usub.sat.vNiW` matching both operand shapes |
| Memory | Plain load and store using consecutive little-endian lanes |

An all-poison input may seed an insertion or serve as an unused shuffle
operand. Only insertion and permutation can preserve a missing lane.
Reading one with extraction, arithmetic or a store fails translation.
Unsupported cases include vector parameters, returns, PHIs, dynamic
indices, floating or scalable vectors, masks with poison elements,
atomic access and volatile access. Scalar GEP can address the first byte.
No vector layout for allocation or GEP is inferred.

Lane temporaries count against the function register limit. Vector expansion
may add at most 65,536 instructions per module. Fuel is charged after
lowering. Memory operations check each lane. For a failed store the guest
can have partially updated staging memory. The host buffer is committed
only on successful return. Tests in [vectors.rs](../tests/vectors.rs)
exercise overlapping unaligned ranges, saturated subtraction, lane order,
wrapping arithmetic, malformed operands and transactional failure.

## Upstream check

Clang 19.1.7 LZ4 v1.10.0 with default vectorization passed frontend
validation at -O2 and -Os on x86-64 Linux (53 and 54 definitions).
The [round-trip script](../scripts/compat-lz4-roundtrip.sh) with
`LZ4_VECTORIZE=1` also extracts the internal `LZ4_renormDictT` function
using matching `llvm-extract`. Set `LLVM_EXTRACT=llvm-extract-19` if needed.
It requires the four-lane saturating subtraction intrinsic in that routine.

The local generated Rust check set the 32-bit stream offset to 2^31 and
used a one-byte next input to trigger renormalization. The 4,096 dictionary
entries straddled the subtraction threshold. Every output lane matched
unsigned saturating subtraction and the stream offset became 65,536.
This fixture targets the pinned implementation and layout. Its synthetic
stream state is independent of the native compression oracle.
