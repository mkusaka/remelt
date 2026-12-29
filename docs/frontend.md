# LLVM assembly frontend

Remelt consumes line-oriented LLVM assembly from Clang. Start with valid IR,
little-endian storage and a 64-bit default pointer layout. For independent LLVM
validation, run `llvm-as` on the same text. Remelt checks the invariants its own
execution model needs. It is not a general replacement for the LLVM verifier.

## Input contract

- Put each definition header, block label, instruction and closing brace on its
  own line. Use unquoted names and explicit argument identifiers. An unlabeled
  entry block takes the next unnamed slot after the numbered arguments.
- Use opaque `ptr`, `void` results, scalar `i1` through `i64`, `float` and `double`. Storage supports
  pointers, float, double and i1/i8/i16/i32/i64 elements. Single-dimensional stack arrays
  use a zero base index before element selection. An array of named records
  also permits further field projection. See [record layout](#literal-and-named-struct-layout).
- [First-class record values](aggregates.md) have a separate contract from
  storage layout. The frontend supports flat literal insertion and extraction,
  signed and unsigned overflow pairs, and private compare-exchange results.
  [Fixed integer vectors](vectors.md) lower to scalar lanes. The ordinary
  function ABI still accepts only scalar arguments and scalar or void results.
- Pass scalar float and double values as their unsigned bit patterns. Decimal
  literals must be finite and include a decimal point. A float must narrow
  exactly from the parsed binary64 value. Hexadecimal constants use LLVM's
  16-digit binary64 notation, including widened binary32 constants. Narrowing
  a NaN literal requires a representable payload. Scalar arithmetic, comparisons
  and conversions use default floating behavior. Fast-math flags are rejected.
  Scalar `llvm.fma` and `llvm.fmuladd` calls accept matching `f32` and `f64`
  suffixes. Both use a single rounding. A native compiler can choose separate
  rounding for `llvm.fmuladd` and produce a different low bit or a different
  result after cancellation. Use `-ffp-contract=off` for a reference program
  that requires separate multiply and add operations.
- Supported operations cover integer arithmetic and shifts, bitwise operations,
  integer and pointer comparisons, integer extension and truncation, select,
  phi, alloca, load, store, GEP, direct and local indirect calls, branches, switch and returns. The scalar
  LLVM minimum, maximum, unsigned saturating addition and unsigned saturating
  subtraction intrinsics lower to binary ops. [Atomic operations](atomics.md)
  assume private single-thread guest memory. Nonvolatile memcpy, memmove and
  memset intrinsics accept default-address-space pointers and integer lengths.
- A switch may span multiple lines. The validator checks the original edge
  multiplicities and requires equal phi values on parallel edges. Lowering
  emits a chain of equality tests, reassigns phi arms to the resulting blocks
  and coalesces duplicate arms once their new predecessors are known.
- The decoder indexes every function, label and register before resolving uses.
  It checks signatures, register types, terminators, predecessor sets and SSA
  dominance. A phi operand belongs to its predecessor edge. Iterative DFS
  computes reverse postorder. Repeated predecessor intersections compute
  immediate dominators until stable, then dominator-tree preorder intervals
  answer each dominance query. The independent test oracle removes each
  candidate node and recomputes reachability on all 4,096 four-node directed
  graphs without incoming edges to entry. It tests reachable graphs for
  dominance and checks that disconnected graphs are rejected.
- Calls require a definition in the same module, a supported intrinsic or a
  matching external C absolute-value or allocation shim. Local definitions take
  precedence over `abs` (i32), `labs` (i32 or i64) and `llabs` (i64). The shims
  trap on signed minimum. No system symbols are dynamically resolved.
  Scalar `llvm.abs`, `llvm.ctpop`, `llvm.ctlz`, `llvm.cttz`, `llvm.bswap` and
  `llvm.bitreverse` use width-aware bit operations. For intrinsic inputs where
  a true flag permits poison, the runtime picks the corresponding false-flag
  result. This choice preserves the defined cases without tracking poison.
  Lifetime start and end markers validate their operands and lower to no-ops.
  Stack slots stay allocated until return. This assumes valid lifetime use.
  Declarations are informational. Metadata, source paths and attribute groups
  are omitted. Common Clang flags such as `nsw` do not cause dynamic checks.
  The intended scope is defined executions satisfying those promises.
  [Poison tracking](#explicit-phi-poison) is partial. General ABI interoperability
  and arbitrary pointer representations are outside this contract.
- Explicit undef values outside scalar `freeze`, PHI and `select` inputs, volatile accesses and [unsupported atomic forms](atomics.md), inline
  assembly, external mutable storage, native callbacks, unreachable blocks and
  vector operations outside the [fixed integer subset](vectors.md) are among the unsupported inputs. Rejecting a module before
  emission keeps unsupported operations visible.

## Allocation calls

External C allocation calls require the following LP64 signatures.

| Symbol | Result | Operands |
| --- | --- | --- |
| `malloc` | `ptr` | `i64` |
| `calloc` | `ptr` | `i64, i64` |
| `realloc` | `ptr` | `ptr, i64` |
| `free` | `void` | `ptr` |

The frontend checks argument count, call-site types, SSA operands, result
type and destination. Allocation results need a register. A local definition
takes precedence even when it occurs later in the module. Common Clang
attributes including `noalias`, `allocptr`, `noundef`, `nonnull` and
`dereferenceable_or_null` can accompany these calls. The decoder does not
infer allocation sizes from attributes or verify attribute promises.

A missing triple uses Remelt's LP64 model. With an explicit triple the
allocator path recognizes selected 64-bit Unix targets, including x86-64
and AArch64 Linux and macOS. It rejects Windows LLP64 and 32-bit size
arguments. This check is specific to these shims and is not an ABI classifier.
Only direct, default C calling convention calls use the guest allocator.

## Module globals

The module can contain 1,024 private or internal global definitions totaling
at most 1 MiB of decoded bytes. The budget includes `zeroinitializer` arrays.
Supported array elements are i8, i16, i32 and i64, with little-endian storage.
Each initializer must match the declared length and element type exactly.

```llvm
@weights = internal constant [2 x i32] [i32 7, i32 -1], align 4
@label = private unnamed_addr constant [4 x i8] c"A;B\00", align 1
```

LLVM byte strings decode two hexadecimal digits after a backslash or a
doubled backslash. No terminator is added. A semicolon or metadata-like
sequence inside the string is data. Trailing alignment and numbered metadata
attachments are parsed separately. Address operands such as `ptr @weights`
refer to guest storage by declaration order.

A named record with exactly one i8, i16, i32 or i64 field can also be a
constant. The explicit field type must equal the declared type and the entire
record size must equal the field width in bytes. The record shares the same
decoded size budget as arrays. For example, `%Word = type { i32 }` permits
`@one = private constant %Word { i32 1 }`. This does not permit general
aggregate initializers or relocations.

The same initializer forms support private and internal writable storage
with the `global` keyword. Both forms also support scalar i8, i16, i32 and
i64 integer literals or zero initializers. Immutable arrays and writable
objects each have their own declaration-order ID range. A writable global
survives all nested calls of one invocation. A fresh top-level invocation
starts from the initializer, including after a trap. Loading or writing a
global never gives the guest a host address. Passing a global to guest
free or realloc fails. Only the buffer API commits output across invocations.
Do not assume process-wide mutable state or linkage to a native C global.

For LZ4 1.10.0 the earlier 512-block cap stopped
`LZ4_compress_fast_continue`. With the larger budget and named record
resolution, the Clang 19 -O2 and -Os modules passed layout resolution.
Guest address support advances both past the cast at line 46. The default
-O2 build next stopped at a vector load on line 277 and -Os at a vector
insertion on line 10,368. Fixed vector lowering accepted both modules. The
-O0 module stopped at line 10,315 during block collection in
`LZ4_compress_fast_extState`, before global decoding. In a separate probe,
LLVM 19 accepted the same -O0 type and global declarations plus an i32
load from the `%union.anon { i32 1 }` constant. The interpreter returned 1.
With the revised limits, [all six Clang levels](optimization-levels.md) passed validation.

## Literal and named struct layout

An unpacked literal or named struct in `alloca` or `getelementptr` may contain
1 to 256 fields. Literal structs take scalar fields only. The supported target model uses little-endian
storage, 64-bit default pointers and natural field alignment. Each supported
scalar aligns to its storage size (one byte for i1). The total size includes
padding to the largest field alignment. With no DataLayout line, Remelt
assumes this model, including eight-byte i64 alignment. When a layout is
supplied, struct i64 fields require an explicit `i64:64` ABI alignment.
Conflicting alignment and default pointer directives are rejected for these
structs. This is a narrow check rather than a full LLVM DataLayout parser.

A signed constant or dynamic first index strides by the padded record
size. With field selection, a nonzero or variable first index consumes an
extra temporary and GEP before the constant in-range i32 field offset.
For example, `getelementptr { i32, i8 }, ptr %p, i64 %i, i32 1` selects
the byte at offset 8 × i + 4. Each intermediate displacement must fit the
guest offset representation. A contiguous buffer can thus hold several
records. Fixed arrays of named records are supported both as standalone
storage and as fields of another named record. Their stride includes
the element's tail padding and their alignment is the record's alignment.
A standalone array still requires a zero first index before dynamic
element selection. After indexing the array, field selection can continue
into the selected record. An array of records must be nonempty.
Packed or empty structs, inline nested literals and direct aggregate loads,
stores or returns are also outside the subset.

Named structs additionally permit other named structs and nonempty fixed
arrays of supported scalars as fields. Alignment is the maximum field
alignment. Arrays use element alignment. The decoder memoizes named layouts,
rejecting by-value cycles, nesting beyond 16 record levels or a record size
over 16 MiB. A GEP can traverse several constant field indices followed by
a signed scalar array index. The runtime uses allocation bounds, not a
separate array-subobject bound. A variable array index after a nonzero
field offset requires an extra register and one more guest GEP.

The shape `{ [4096 x i32], ptr, ptr, i32, i32, i32 }` has a 16,416-byte
stride with the last i32 at offset 16,408. A regression case accesses this
table through a forward-declared wrapper and checks both offsets and values.

Up to 1,024 named definitions such as `%struct.Entry = type { i8, i32, i16 }`
can appear at module scope. The decoder resolves names against the final
layout before processing function bodies. The type namespace is independent
of SSA values. Unresolved names, duplicates, opaque structs and by-value
recursion produce errors. Pointer fields use opaque `ptr`.

A Clang 19 probe passed a local C struct with unsigned char, unsigned int
and unsigned short fields to a non-inlined function that returned
`value + tag * count`. The wrapper assigned the fields from an unsigned
32-bit input `n` using `n`, `n * 43u` and `n >> 8`, respectively. For each
`n = i * 2654435761u` with `i` from 0 through 4,095, generated Rust with
`--opt` matched Clang's native `-O2` result. All six input optimization levels
(`-O0`, `-O1`, `-O2`, `-O3`, `-Os`, `-Oz`) emitted the named definition
above, giving 24,576 comparisons on x86-64 Linux.

For the nine-field example in `tests/structs.rs`, LLVM 19 `opt -passes=instcombine`
folded null-base field GEPs followed by pointer-to-integer conversions to byte
offsets 0, 4, 8, 16, 24, 32, 40, 48 and 52. The end offset was 56. The test
checks these values without requiring pointer-to-integer support in Remelt.

## Limits

The parser accepts at most 8 MiB per module, 64 KiB per line, 1,024 definitions,
131,072 total body lines including labels and 256 bytes per identifier. Each function
is limited to 65,536 body lines, 256 arguments, 4,096 blocks and 16,384 registers including arguments.
Each switch is limited to 512 cases. Lowered blocks must fit the same budget.
Vector, aggregate, atomic and selected GEP expansions share a module allowance
of 65,536 extra prefix instructions. Register limits also apply to temporary
values and poison shadows. These are implementation budgets. They do not imply an execution time limit.

## Experiments

The integration test in `tests/clang.rs` emits IR for an unsigned iterative
calculation with a non-inlined call, absolute value, byte swapping, population
count and leading and trailing zero counts. It compiles that same IR into
a native executable and compares the output for 256 inputs with interpreted
execution before and after folding, and with compiled generated Rust. Clang 19
passed at `-O0`, `-O1`, `-O2` and `-O3` on x86-64 Linux. Set `CLANG` to select another
compiler. The test requires rustc and, on Linux, mold.

A separate Clang 19 probe combining array summation, a square function, a direct
call and recursive Fibonacci parsed at `-O0`, `-O1` and `-Os` with vectorization
disabled. At `-O2` and `-O3`, loop unrolling introduced a phi with an explicit
poison input. This motivated the limited PHI tracking described below.
This is a parser observation, not a correctness claim for the probe.


## Explicit PHI poison

Each scalar PHI incoming `undef` and each literal `undef` operand of a
scalar `select` is independently refined to all-zero bits (integer zero,
floating positive zero or null pointer). An undefined select condition
therefore chooses the false arm. This permits the [Clang -O1 LZ4
module](optimization-levels.md) to pass frontend validation. This chooses one
permitted result. It does not model nondeterministic choices or imply
equivalence to a native run that observes a different undefined value.
Explicit poison follows a separate path.

The initial frontend rejected a poison arm even when its value was never
observed. Clang 19 emits such arms for unrolled loops in zlib. The lowering
now follows the PHI dependency graph, including cycles. For each affected
destination it creates a parallel one-bit PHI. An inactive payload is stored
as zero, with its poison flag set. PHI copies transfer both fields using
the predecessor state. A concrete value on a later edge clears that flag.
An unchosen select arm does not trigger a check.

A scalar freeze of a poison value chooses zero. The one-bit shadow follows
PHIs, scalar selects, modular arithmetic, bitwise operations, min/max,
unsigned saturating operations, scalar non-pointer comparisons and selected
casts. A poisoned condition poisons the select result. The other arm has
no effect. A variable shift with an oversized count sets the shadow and
substitutes a safe count for evaluation. This permits the speculative
shift in optimized Lua to be discarded by a later select.

An immediate count at least as large as the operand width poisons
`shl`, `lshr` and `ashr`. The count is read as an unsigned bit pattern.
The frontend replaces the invalid operation with an explicit poison
selection before building shadow dependencies. This avoids executing
an invalid host shift. An unchosen arm can now be discarded, a freeze
can choose zero, and returning or storing the poisoned result traps.
[Shift tests](../tests/poison.rs) check the defined observations with
LLVM and native Clang. They compare a frozen value with itself because
the particular value chosen by a native compiler is unspecified.

Branches, stores, calls, returns and operations without deferred handling
guard flagged operands before use. This remains conservative for poison
whose effects could be discarded later. Arithmetic flags and general undef semantics remain outside
the supported subset. Shadow instructions count towards register and fuel
budgets. See the [zlib experiment](library-gaps.md).

## Guest addresses

`ptrtoint ptr ... to i64` and `inttoptr i64 ... to ptr` preserve the guest
address bits. Identity bitcasts are supported for scalars including pointers.
Use explicit pointer conversions when crossing between pointer and integer
types. Other integer widths and address spaces are rejected.

An allocation begins at offset zero. The high 32 bits identify its guest
allocation and the low 32 bits hold the byte offset. Null encodes as zero.
Equality and inequality compare all bits. Unsigned pointer ordering requires
matching high halves and rejects literal null operands. Signed pointer
ordering is unsupported. Casts never produce a host pointer. Access still
checks the guest allocation and range.

Use address arithmetic for round trips or offsets within a single object.
Integer arithmetic can change the allocation ID and does not carry provenance.
The IDs provide no isolation between guest objects. Native address values,
relative placement of different objects, address-dependent hashing and the
alignment of an arbitrary native caller's buffer have no equivalence guarantee.

## Local callback dispatch

A pointer operand naming a defined function becomes a guest token.
A call through a register checks the token against locally defined
functions with matching parameter types, return type and calling
convention (C or fastcc). A call site can have at most 64 matching
functions. A mismatched signature, a null address or an unknown token
cannot invoke host code. Calls use the same bounded frame stack and
fuel rules as direct calls.

The function IDs start at 0xb0000000 in the upper address word.
They do not designate data allocations. Tokens are predictable and
are not capabilities. The contract assumes a valid target and satisfied
LLVM calling attributes. There is no support for foreign callbacks,
varargs, loading a native address or dynamic symbol resolution.

The generated tests compile a C function pointer selection with Clang
at -O0, execute the same assembly natively and compare 512 results with
the interpreter and generated Rust. Additional tests cover missing
targets, incompatible equal-width types and exhaustion on return.
