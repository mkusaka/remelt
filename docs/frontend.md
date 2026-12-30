# LLVM assembly frontend

Remelt consumes line-oriented LLVM assembly from Clang. Start with valid IR,
little-endian storage and a 64-bit default pointer layout. For independent LLVM
validation, run `llvm-as` on the same text. Remelt checks the invariants its own
execution model needs. It is not a general replacement for the LLVM verifier.

## Input contract

- Put each definition header, block label, instruction and closing brace on its
  own line. Use unquoted names except for [qualified C++ record types](date.md#qualified-names).
  Give arguments explicit identifiers. An unlabeled
  entry block takes the next unnamed slot after the numbered arguments.
- Use opaque `ptr`, `void` results, scalar `i1` through `i64`, `float` and `double`. Storage supports
  pointers, float, double and i1/i8/i16/i32/i64 elements. Ordinary scalar
  `load i24` and `store i24` also access three consecutive little-endian bytes,
  as in Clang's copy of a three-byte C++ object. No fourth byte is accessed
  or initialized. This does not define an i24 allocation size, record field,
  GEP stride or atomic operation. Single-dimensional stack arrays
  use a zero base index before element selection. An array of named records
  also permits further field projection. See [record layout](#literal-and-named-struct-layout).
- [First-class record values](aggregates.md) have a separate contract from
  storage layout. The frontend supports flat literal insertion and extraction,
  signed and unsigned overflow pairs, and private compare-exchange results.
  [Fixed integer vectors](vectors.md) lower to scalar lanes. The ordinary
  function ABI uses scalar operands and scalar or void results. See also
  [Clang record parameters](record-abi.md) for byval, sret and two-field register results.
- Pass scalar float and double values as their unsigned bit patterns. Decimal
  literals must be finite and include a decimal point. A float must narrow
  exactly from the parsed binary64 value. Hexadecimal constants use LLVM's
  16-digit binary64 notation, including widened binary32 constants. Narrowing
  a NaN literal requires a representable payload. Scalar arithmetic, comparisons
  and conversions use default floating behavior. Fast-math flags are rejected.
  Scalar `llvm.fabs` and `llvm.copysign` accept matching `f32` and `f64`
  suffixes. They clear or replace only the sign bit, including on signed
  zeros and signaling NaNs. The lowering uses one or three integer bitwise
  instructions respectively, so fuel follows those operations.
  Scalar `llvm.sqrt`, `llvm.floor`, `llvm.ceil`, `llvm.trunc`, `llvm.round`
  and `llvm.roundeven` use the declared f32 or f64 precision. Round breaks
  ties away from zero, while roundeven chooses the even integer. These
  operations require the default FP environment, including nearest-even
  rounding and unobservable exception flags. NaN payloads may differ.
  Scalar `llvm.fma` and `llvm.fmuladd` calls accept matching `f32` and `f64`
  suffixes. Both use a single rounding. A native compiler can choose separate
  rounding for `llvm.fmuladd` and produce a different low bit or a different
  result after cancellation. Use `-ffp-contract=off` for a reference program
  that requires separate multiply and add operations.
- Supported operations cover integer arithmetic and shifts, bitwise operations,
  integer and pointer comparisons, integer extension and truncation, select,
  phi, alloca, load, store, GEP, direct and local indirect calls, branches, switch, indirectbr and returns. The scalar
  LLVM minimum, maximum, unsigned saturating addition and unsigned saturating
  subtraction intrinsics lower to binary ops. [Funnel shifts, signed
  saturation, three-way comparisons and branch hints](intrinsics.md) lower to scalar operations.
  [Atomic operations](atomics.md)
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
  matching external [C library](libc.md), absolute-value or allocation shim. Local definitions take
  precedence over `abs` (i32), `labs` (i32 or i64) and `llabs` (i64). The shims
  trap on signed minimum. No system symbols are dynamically resolved.
  Scalar `llvm.abs`, `llvm.ctpop`, `llvm.ctlz`, `llvm.cttz`, `llvm.bswap` and
  `llvm.bitreverse` use width-aware bit operations. For intrinsic inputs where
  a true flag permits poison, the runtime picks the corresponding false-flag
  result. This choice preserves the defined cases without tracking poison.
  Lifetime start and end markers validate their operands and lower to no-ops.
  Stack slots stay allocated until return or an explicit [stack restore](stack-checkpoints.md). Counted alloca accepts integer counts up to 64 bits. This assumes valid lifetime use.
  Declarations are informational. Metadata, source paths and attribute groups
  are omitted. Common Clang flags such as `nsw` and the `nneg` flag on
  `zext` or `uitofp` do not cause dynamic checks. For example, LLVM 19
  at `-O2` can turn `sitofp` after a mask that clears the sign bit into
  `uitofp nneg`. The unsigned conversion is exact whenever the original
  signed conversion is exact and otherwise rounds in the same way.
  The intended scope is defined executions satisfying those promises.
  [Poison tracking](#explicit-phi-poison) is partial. General ABI interoperability
  and arbitrary pointer representations are outside this contract.
- Explicit undef values outside the [documented scalar forms](#explicit-phi-poison), volatile accesses and [unsupported atomic forms](atomics.md), inline
  assembly outside the [branch templates](#asm-goto) and
  [empty register templates](#compiler-hints-and-empty-register-templates),
  external mutable storage, native callbacks, unreachable blocks and
  vector operations outside the [fixed numeric subset](vectors.md) are among the unsupported inputs. Rejecting a module before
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

## Computed goto

`blockaddress(@function, %label)` resolves after the whole module has
been indexed. It represents a non-entry block with a guest code token.
The high 32 bits contain 0xa0000000 plus the function index shifted left
12 bits plus the original block index. The low 32 bits are zero. The
function and block limits keep these IDs outside all installed data
objects and callback IDs. These are module-relative values, not native
addresses or unforgeable capabilities.

`indirectbr` accepts up to 512 distinct non-entry destinations. The
validator checks the original incoming edges before lowering to the same
comparison chain used for switch. An unlisted destination, a token from
another function or an empty destination list reaches a trap. A valid
jump always lands in the current function. The extra comparison and
trap blocks count toward the block and fuel budgets. PHI operands are
reassigned to the comparison blocks that take the respective edges.

[Label proofs](../proofs/labels.py) extract the packing expression and
check the decoding, uniqueness and address-space separation properties.
Changing the shift from 12 to 11 caused the decoding proof to fail.
The native Clang comparison in [computed_goto.rs](../tests/computed_goto.rs)
checks 256 inputs at each of -O0, -O1, -O2, -O3, -Os and -Oz against
the interpreter and emitted Rust before and after optimization. The proof
does not establish correctness of the whole control-flow rewrite.

## Variadic calls

For explicitly targeted x86_64 Linux LP64 modules, a direct C-convention
call with an explicit variadic function type can resolve to a local
definition. Fixed arguments are pointers or i1/i8/i16/i32/i64. Anonymous
arguments are promoted i32, i64 or pointer values, with at most 256 total
arguments and at most 255 fixed ones. Variadic definitions are callable
only from guest code. The interpreter, generated Rust entry points, local
indirect dispatch and C exports all omit them from public entry lookup.
This does not resolve printf or forward calls to the host.

The caller reserves one guest stack area, sized to the largest variadic
call in the function and reused across loop iterations. Each recursive
activation owns its own area. A hidden guest pointer follows the named
arguments. Six eight-byte general-purpose slots occupy offsets 0 through
47. The remaining register-save area is reserved through offset 175.
Stack arguments start at offset 176 with an eight-byte stride. Only
the anonymous values are materialized. A maximum-size area costs 2,176
bytes plus one guest allocation. Lowered instructions count toward fuel,
register and expansion limits.

`llvm.va_start` initializes a 24-byte System V AMD64 cursor. Clang's
explicit loads, comparisons and pointer arithmetic can then traverse it.
`llvm.va_copy` copies the cursor, and `llvm.va_end` requires no guest
cleanup. An explicit `va_arg` on a supported promoted type advances the
GP offset until exhausted and then the overflow pointer. As with C, the
guest must use a live cursor, read only supplied arguments and use the
correct promoted types. The frontend does not infer these preconditions
from Clang's lowered loads. Floating, aggregate, vector and nonstandard
calling conventions are outside this ABI.

[Variadic proofs](../proofs/variadic.py) extract the slot helper and check
its offset, alignment and bounds. Additional arithmetic lemmas establish
frame separation between slots and cursor progression at the GP boundary.
The latter proofs model the expected arithmetic and check source anchors.
They do not verify the entire lowering. [Tests](../tests/variadic.rs)
exercise repeated calls, overflow, fixed stack parameters and unsupported
shapes. The [Clang differential](../tests/computed_goto.rs) also exercises
an unedited C translation unit using va_copy, pointers, 32-bit and 64-bit
integers across the register boundary at all six optimization levels.

## Module globals

The module can contain 1,024 global definitions totaling
at most 1 MiB of decoded bytes. The budget includes `zeroinitializer` arrays.
Private and internal definitions can be immutable or writable. A
`dso_local constant` definition also works when its address resolves
inside the linked guest. It does not create a native export.

Supported array elements are i8, i16, i32, i64, float, double and opaque pointers,
with little-endian storage. Pointer arrays permit null, local function
symbols, module data symbols and block addresses. Forward references
are resolved by assigning IDs before decoding any initializer. Constant
GEPs on a global operand use the same signed offset checks as runtime
GEPs. At most 16 nested expressions are accepted. Each expression
can step by the padded size of its source type and optionally select
one array element or a constant i32 record field. The optional inbounds,
nusw and nuw flags are accepted on the defined-input domain and do
not remove any guest range checks. Tables of those scalar types up to sixteen dimensions accept complete typed
rows or zero initialization. Each inner extent must be nonzero and match
the declared shape, even if another shape occupies the same bytes. Other
relocations are outside this contract.
Each initializer must match the declared length and element type exactly.

[The scalar row check](../proofs/scalar_rows.py) extracts the nesting,
extent, type and budget guards and checks the recursive append pattern.
For each positive inner extent the checked product cannot shrink. Given
a representable row size, Z3 checks the outer count against the remaining
budget, including a zero count. If each recursive call returns one full
row, the space remaining before each append suffices and the final size
equals the checked product. The check also compares each scalar byte with
the corresponding low-order byte of its bit pattern. It assumes 64-bit
`usize`, structural equality of dimensions and types, and correct scalar
and pointer resolution. Eight mutations must yield counterexamples.

```llvm
@weights = internal constant [2 x i32] [i32 7, i32 -1], align 4
@label = private unnamed_addr constant [4 x i8] c"A;B\00", align 1
```

Clang's private unnamed-address `.rel` switch tables may contain 1 to
256 i32 entries with the exact form `trunc(target - table)` using i64
pointer conversions. Each target must be a read-only data symbol. The
frontend recognizes a direct `llvm.load.relative.i64(ptr @table, i64
%byte_offset)` with its matching declaration. It resolves the entries to
guest pointers and selects by byte offset. Unaligned offsets and offsets
outside the table trap. This assumes the native linker places the targets
within signed 32-bit reach of the base. The table counts toward the global
byte budget and has no guest address. Raw loads, pointer escapes and
cross-table relocations fail validation. See the [relative table tests](../tests/relative_tables.rs).

LLVM byte strings decode two hexadecimal digits after a backslash or a
doubled backslash. No terminator is added. A semicolon or metadata-like
sequence inside the string is data. Trailing alignment and numbered metadata
attachments are parsed separately. Address operands such as `ptr @weights`
refer to guest storage by declaration order.
The [byte string check](../proofs/scalar_rows.py) also matches the decoder
loop and enumerates every literal byte, truncated escape and pair of bytes
following a backslash. It compares the number consumed and the decoded
byte with a table of upper- and lowercase spellings. It assumes the
standard digit conversion and starts after the quoted text is isolated.
Eight additional mutations alter bounds, branches, radix or nibble order.

Named records can contain i8, i16, i32, i64, float, double, pointers and
nested named records. Named and literal records support fixed arrays
of i8, i16, i32, i64 or pointers. Explicit initializers must match the
element type and count, even for an all-zero field. Clang 20 uses a
trailing byte array for explicit padding in some constant descriptors.
Arrays of records use the padded storage size as
their stride. Every explicit field must match its declared type.
Padding bytes are set to zero. The record shares the same
decoded size budget as arrays. For example, `%Word = type { i32 }` permits
`@one = private constant %Word { i32 1 }`. This does not permit general
aggregate initializers or relocations.

Arrays of float or double elements use the scalar floating literal rules.
This includes signed zero, exactly representable hexadecimal NaN payloads
and nested rows. The shape and element type must match at every level.

The same initializer forms support private and internal writable storage
with the `global` keyword. Both forms also support scalar i8, i16, i32 and
i64 integer literals or zero initializers. Immutable arrays and writable
objects each have their own declaration-order ID range. A writable global
survives all calls in one [instance](instances.md). A fresh free call
starts from the initializer, including after a trap. Loading or writing a
global never gives the guest a host address. Passing a global to guest
free or realloc fails. Only the buffer API commits a guest byte region to a caller slice.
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
With an explicit supported target data layout, a named packed struct
uses byte alignment and places its fields consecutively without tail
padding. An embedded record keeps its own size and internal padding.
A nonzero packed global initializer must use the matching angle brackets
around its field list. The C binding generator treats a packed by-value
argument as opaque even if all its fields are scalar.
Packed literals in GEP or alloca, empty structs, inline nested literals
and direct aggregate loads, stores or returns remain outside the subset.

Named structs additionally permit other named structs and nonempty fixed
arrays of supported scalars as fields. Unpacked alignment is the maximum
field alignment. Arrays use element alignment. The decoder memoizes named layouts,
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

A direct call to an internal or private function may pass a literal
`poison` for a bare integer parameter that is never referenced. The
parser checks every block of the callee, including unreachable code.
The unused slot receives zero. This exception also applies to numeric
two-field returns. It excludes indirect calls, annotated parameters
and annotated arguments. [Tests](../tests/poison.rs) check these limits.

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
casts. Total scalar bit intrinsics, floating negation, binary floating
arithmetic, fused multiply-add, floating rounding and square root, integer-to-float conversion and floating width changes also
carry the shadow. The unflagged scalar integer operations `add`, `sub`,
`mul`, `and`, `or`, `xor`, `shl`, `ashr` and `lshr` accept literal poison and undef
operands. Scalar floating arithmetic, comparisons, sign operations,
rounding, square root and multiply-add also accept these literals.
Literal poison propagates and undef chooses zero independently at each
use. A poisoned condition poisons the select result. The other arm has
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
types. Pointer-to-integer conversions require the default space and i64.

For x86-64 Linux LP64 a flat address-space-1 data pointer may cross
to or from the default space using `addrspacecast`. This subset requires
an explicit little-endian data layout. Spaces 0 and 1 must use ordinary
integral 64-bit pointers, natural alignment and 64-bit indices, with the
standard layout defaults when a pointer entry is absent. Special pointer
flags, non-integral spaces, alternate program, global or stack defaults,
narrow pointers and other cast destinations are rejected. This is a
target-specific aliasing rule. Pointer width alone cannot establish it
on GPUs or segmented targets.

The two LLVM types remain distinct through SSA validation, calls, PHIs,
selects, memory accesses and GEP. Assignment between them requires a cast.
Only after validation does the cast lower to an identity bitcast on the
guest allocation and byte offset. No new allocation or host address is
created. The parser proof checks the accepted type pairs. Kani's
`bitcasts_and_float_signs_preserve_payloads` covers the runtime identity
operation. The target assumptions are checked against native Clang with
a C address-space attribute and a read-modify-write through both aliases
in [computed_goto.rs](../tests/computed_goto.rs).

An allocation begins at offset zero. The high 32 bits identify its guest
allocation and the low 32 bits hold the signed byte offset. Null encodes as zero.
A non-inbounds GEP may temporarily move before the allocation and a
later GEP may move back. Arithmetic checks the signed displacement before
packing the low word. Negative offsets cannot pass a memory access or
a checked region return. Comparisons and integer casts still use the
encoded bits for `ptrtoint` and `inttoptr`. Only use a negative
intermediate for further GEP arithmetic.

For the flat layout above, `ptrtoaddr` reads the i64 address of a
pointer in space zero or one. It preserves the token for nonnegative
offsets and traps on a negative offset. For example, stepping back one
byte from the base produces a low word of `0xffffffff` without borrowing
from the allocation ID. Subtraction after an unchecked conversion would
give 4,294,967,295 instead of −1. A later GEP can still restore the base
before the address is read. No check for dereferenceability is implied.

The input must obey LLVM's inbounds preconditions wherever asserted.
Equality and inequality compare all bits. Unsigned pointer ordering requires
matching high halves and rejects literal null operands. Signed pointer
ordering is unsupported. Casts never produce a host pointer. Access still
checks the guest allocation and range.

One closed interval test admits different allocations. Given lengths
from calls named `strlen(a)` and `strlen(b)`, Clang may test whether
`a + len(a) < b` or `b + len(b) < a` to decide whether strings overlap.
The decoder requires consecutive byte GEP, unsigned comparison, byte GEP,
unsigned comparison and select, each comparison consumed only by that
select. Each successful GEP preserves its allocation ID. If IDs differ,
one comparison is true regardless of their ordering. With equal IDs
the original comparison is unchanged. No address ordering is exported.
The argument also holds for a user definition of strlen returning other
lengths whenever both checked offsets are representable.

Use address arithmetic for round trips or offsets within a single object.
An i64 ptrtoint constant expression on a global or its constant GEP
uses the same guest token as a register cast. A local SSA register or
a function symbol cannot serve as the base of this constant form.
Integer arithmetic can change the allocation ID and does not carry provenance.
The IDs provide no isolation between guest objects. Native address values,
relative placement of different objects, address-dependent hashing and the
alignment of an arbitrary native caller's buffer have no equivalence guarantee.

## Local callback dispatch

A pointer operand naming a defined function becomes a guest token.
A call through a register checks the token against locally defined
functions with matching parameter types, return type and calling
convention (C or fastcc). This includes numeric two-field returns. The
hidden result slot stays private to the guest calling convention, and
fastcc functions remain excluded from C exports. A call site can have at most 64 matching
functions. A mismatched signature, a null address or an unknown token
cannot invoke host code. Calls use the same bounded frame stack and
fuel rules as direct calls.

The function IDs start at 0xb0000000 in the upper address word.
They do not designate data allocations. Tokens are predictable and
are not capabilities. The contract assumes a valid target and satisfied
LLVM calling attributes. There is no support for foreign callbacks,
indirect variadic calls, loading a native address or dynamic symbol resolution.

The generated tests compile a C function pointer selection with Clang
at -O0, execute the same assembly natively and compare 512 results with
the interpreter and generated Rust. Additional tests cover missing
targets, incompatible equal-width types and exhaustion on return.

## C cleanup with non-throwing local calls

For the Itanium C++ personality see [scalar exceptions](exceptions.md).

Clang C code using the cleanup attribute and `-fexceptions` may emit
`invoke` before it sees a later definition of the callee. Remelt can
normalize that instruction to a direct call and normal branch
when the function uses the GCC C personality, the callee is defined in
the same module and exceptional cleanup blocks form a suffix. The
destination must begin with a cleanup landing pad. Both the normal
and unwind targets may follow the call on one line or share the next
line. The cleanup clause may appear on the landing pad line or on
the following line. Compact invokes expand by one line and subsequent
diagnostics use normalized line numbers. Normal targets,
registers and predecessors still pass ordinary SSA validation. Any
reference from retained code to removed blocks must resolve or fail.

This relies on valid LLVM input and the closed guest call graph. Remelt
has no native callback or unwind result. A successful call selects the
normal destination and charges the lowered call and branch. Guest traps
terminate execution and never enter the exception handler. Cleanups on
the normal path run as ordinary instructions. There is no emulation of
foreign exceptions, long jumps, handler selection or stack unwinding.
The [Clang tests](../tests/computed_goto.rs) observe the normal cleanup's
effect across six optimization levels and reject a missing callee or
incompatible handler.

The [shared cleanup fixture](../tests/cleanup.ll) sends two invokes to
the same cleanup block. A PHI on the normal edge selects the returned
value. [Regression tests](../tests/cleanup.rs) compare the compact and
expanded forms, check fuel exhaustion and a division trap, and reject
invalid PHI predecessors, operands and unsupported exception clauses.

## Compiler hints and empty register templates

`llvm.prefetch.p0` checks the pointer operand and constant cache hints
without reading the pointed-to bytes. The read/write and cache-type
fields must be zero or one and locality must be between zero and three.
`llvm.experimental.noalias.scope.decl` accepts a numbered metadata reference.
Both lower to a guest no-op. Remelt makes no optimization based on the
alias scope.

On x86-64 Linux, a non-volatile empty `asm` template with exactly the
constraints `=r,0,~{dirflag},~{fpsr},~{flags}` returns its single `ptr` or
`i64` operand unchanged. Input and output types must match. This tied
register form neither dereferences addresses nor invokes an assembler.
The [native tests](../tests/computed_goto.rs) check both types at six
Clang optimization levels.

## Asm goto

On x86-64 Linux, Remelt translates four one-destination Clang `callbr`
templates with no output operands. Empty assembly falls through. A direct
`jmp` selects the indirect label. A 32-bit register self-test followed
by `je` or `jne` selects the label when the input is zero or nonzero.
The exact strings and supported clobber lists are checked in
[the decoder](../src/callbr.rs). No guest assembly is executed by Remelt.
Other templates, memory effects and targets fail closed.

Lowering preserves both edges for SSA validation, including PHI selection,
then emits a comparison and conditional branch. These consume two units
of fuel together. [The native test](../tests/clang.rs) includes empty,
taken and conditional cases at six optimization levels, along with
rejections for changed operands, clobbers, instructions and targets.

## Global indexing and explicit guest ownership

The [global index model](../proofs/global_index.rs) checks that filtering by
mutability preserves declaration order and that a forward lookup resolves
to the same slot as initialization. The partition lemmas assume unique
names and bounded counts and offsets. Token parsing, name interning and
the Rust map implementation remain outside the model.

The model includes a guest ownership manifest with name equality as
its only string operation. Key zero represents the empty name. Verus
verified 15 obligations in the combined unit with zero errors.

- `insert_once` admits a further name exactly when it is nonempty,
  absent and within the 1,024-entry limit. `consume` relates removing a
  name from the pending set to inserting its definition into the index.
- `missing_prefix` and `selection` use declaration uniqueness to show
  that a name is requested exactly when its definition is writable and
  externally visible. Neither private nor internal symbols can be selected.
- `find_declaration` and `guest_lookup` show that exhausting the pending
  set gives every selected name a declaration and a specific writable
  slot. Its index follows declaration order even if the manifest is reversed.
- `isolated_write` updates that slot in one abstract instance. It preserves
  all other slots there and all bytes in a distinct instance. The model
  treats a successful write as a replacement byte sequence and assumes
  separate instance storage. It does not model concurrent host execution.

[Source checks](../proofs/global.py) guard the manifest checks, header
selection, two indexing counters, residual-name rejection and installation
of fresh bytes. They compare code fragments with the model's expected
operations. [Ownership tests](../tests/ownership.rs) exercise actual parsing,
forward references, exact pointer tokens, the 1,024-name boundary and
independent interpreter sessions, including a trap followed by a second
call in a different session. The caller must establish that native code
does not access these objects outside the [guest instance](instances.md).

A direct void `llvm.assume(i1)` call without operand bundles requires a
true bit. False and tracked poison conditions trap. The check observes
the translator's existing refinements for LLVM flags. It does not
reconstruct all source-level undefined behavior. Scalar pointer globals
can hold null, a guest global address or a guest function token using
the same encoding and byte budget as pointer-array entries.

### Wide products

Unsigned extension from i64 to i128, multiplication of two zero-extended
words, logical right shift by 64, XOR and truncation to i64 are supported
on scalars and corresponding fixed vectors with up to 16 lanes. Each
wide SSA marker has two words per lane. The low product wraps and the
upper product uses a full Rust u128 multiplication. A scalar i128 slot
occupies 16 bytes. Its two loads or stores use little-endian order and
the usual guest checks. High words are eight bytes after low words.
This subset excludes wide call signatures, PHIs and general 128-bit ALU
operations. Unsigned word literals must fit in u64. Explicit flags have
the same defined-input restriction as scalar operations.
