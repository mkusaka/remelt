# Guest C library

The linker recognizes LP64 declarations of memcpy, memmove, memset,
memcmp, bcmp, strcpy, strcat, strdup, strcmp, strncmp, strlen, strnlen, memchr, strchr, strrchr,
qsort, bsearch, tolower and strtod. It appends matching [byte helpers](../src/libc.ll),
[ordering helpers](../src/libc-order.ll) and a [decimal wrapper](../src/libc.rs)
after user functions.
User definitions take priority. Unresolved and incompatible calls fail
validation. No native function or host address is required.

Each helper runs under normal guest initialization, allocation, depth and
fuel checks. Memory transfers use the existing intrinsics. Byte loops
stop at the first applicable bound, mismatch, terminator or match.
The guest `strdup` scans through the first NUL, requests that many bytes
including the terminator from guest `malloc` and copies them on success.
A null result from a guest allocator is returned without a write. The
normal guest resource limits still trap. See the [copy tests](../tests/guest_copies.rs).
For `strrchr`, the scan records the last matching byte and stops only
after checking the first NUL. The search key is truncated to eight bits.
A zero key returns the terminator itself, and a missing key returns null.
Even after a match, the caller must provide initialized bytes through
the terminator. The tests include repeated keys, negative and oversized
keys, empty strings, bytes after NUL and a missing terminator.
Comparison uses unsigned bytes. Only the sign of a nonzero comparison
is portable, and bcmp promises only equality versus inequality. Treat
this linking policy as part of the ABI when replacing a custom libc.

[Native differential tests](../tests/libc_calls.rs) disable Clang builtins
to preserve calls. They compare the same IR with the interpreter and both
Rust emission modes at two optimization levels over all 256 byte values.
The [Verus model](../proofs/byte_scan.rs) proves first-stop and comparison
properties for accessible prefixes of arbitrary length. The caller must
supply initialized storage through the last byte actually visited. The
model assumes the stated extent exists. It does not prove allocation
resolution, IR decoding or correspondence of the emitted control flow.

[Symbolic transition checks](../proofs/byte_steps.py) read the eight
actual LLVM byte loops, check assembly and the shape of entry, PHI,
address, load, return payload and increment instructions, and translate
the branches into bit-vector expressions. Z3 must find no disagreement
with the reference next-step or return decision and byte read order for
any current offset, bound, key or pair of bytes. A flipped comparison
must give a counterexample for every function. This links guest source
to the mathematical recurrence. It still trusts the small checker and
LLVM validation and assumes successful loads when a byte is required.

The guest `strdup` scans through the first NUL, requests that many bytes
including the terminator from guest `malloc` and copies them on success.
A null result from a guest allocator is returned without a write. The
normal guest resource limits still trap. See the [copy tests](../tests/guest_copies.rs).
For the ninth loop, `strrchr`, the checker extracts both comparisons
and the pointer selection from the guest IR. It verifies that each step
keeps the previous pointer on a miss, records the current pointer on a
match, and stops exactly at a zero byte. The two negative controls swap
the selected pointers and invert the termination condition. This covers
one iteration under the same accessible-storage assumption.

## Decimal input

The LP64 `double strtod(const char *, char **)` helper reads a NUL-terminated
guest string of at most 65,536 bytes before the terminator. Every byte read
costs one unit of fuel. A non-null output pointer must address eight writable
guest bytes. Neither pointer leaves guest memory.

The [digit proof](../proofs/decimal.py) checks the exact iterator body
before translating it to a bounded index loop. This assumes that
enumeration before skipping preserves the original byte offsets, that
exhaustion returns the slice length and that `is_ascii_digit` recognizes
bytes 48 through 57. The exponent scanner is extracted directly.

[The symbolic scan checks](../proofs/number_io.py) start with an empty
buffer and check one iteration after any number of successful pushes
through 65,536. They compare the byte request, fuel balance and choice of
failure, completion or append. A NUL at the limit succeeds, while another
nonzero byte at that position fails. For a successful scan and a prefix
count between zero and the input length, the checks show that the optional
64-bit end-pointer store requests exactly the first unconsumed address.
Nine scan mutations exercise these boundaries. The checks assume the
guest load, store and pointer arithmetic contracts and successful host
buffer growth.

Only C-locale decimal input is supported. After ASCII whitespace and an
optional sign, the helper accepts digits with an optional decimal point,
including `.5` and `1.`. An exponent needs at least one digit after its
optional sign. For example, `2e+` yields 2 and leaves the pointer at `e`.
With no conversion the result is positive zero and the pointer stays at
the original input, before any skipped whitespace.

Rust's `f64` parser rounds the consumed prefix. Signed zero and representable
subnormal results are preserved. Decimal overflow returns signed infinity.
Underflow can round to signed zero. Explicit hexadecimal, infinity and NaN
input spellings remain unsupported.
The helper does not model errno or alternate rounding modes. The
[differential tests](../tests/libc_calls.rs) compare both the returned bits
and the consumed length against native C.

## Numeric formatting and scanning

On x86-64 Linux the parser recognizes these direct calls with a declared
`i32 (ptr, ptr, ...)` C signature. The second argument must name an
immutable global containing exactly one listed format and its NUL byte.

| Function | Format | Remaining arguments | Result |
| --- | --- | --- | --- |
| `sprintf` | `%lu` | `i64` | Unsigned LP64 decimal |
| `sprintf` | `%s/` | `ptr` | Guest byte string with a trailing slash |
| `sprintf` | `%s/%lu` | `ptr`, `i64` | Guest byte string, slash and unsigned decimal index |
| `sprintf` | `/%lu%s` | `i64`, `ptr` | Slash, unsigned decimal index and guest byte string |
| `sprintf` | `null` | None | Literal `null` |
| `sprintf` | `%d` | `i32` | Signed decimal text |
| `sprintf` | `%i.%i.%i` | Three constant `i32` arguments | Signed decimal components separated by periods |
| `sprintf` | `u%04x` | `i32` | Literal `u`, then at least four lowercase hexadecimal digits |
| `sprintf` | `%.4x`, `%.4X` | `i32` | At least four unsigned hexadecimal digits in the selected case |
| `sprintf` | `%1.15g`, `%1.17g` | `double` | Finite value with 15 or 17 significant digits before trimming |
| `sscanf`, `__isoc99_sscanf` | `%lg` | `ptr` | One double in writable guest memory on success |

String arguments to these formats must terminate within 65,536 data
bytes. Each input byte through the NUL and each output byte including
the NUL costs one fuel unit. Invalid UTF-8 stays byte-exact. The output
range is checked in full before the first write. The separate strcat
helper scans for the first destination NUL and copies the source there
through its own terminator. As with strcpy the caller must supply
nonoverlapping ranges.

Each call becomes a checked guest operation. The ordinary variadic frame
still accepts only general-purpose arguments. Dynamic formats, extra
arguments, incorrect types and other conversions fail validation.

`sprintf` returns the byte length excluding the NUL and requires space
for the entire terminated result. For `%g`, the rounded decimal exponent
selects scientific notation below -4 or at least the precision. Trailing
fractional zeros and a redundant point are omitted. Nonfinite values trap.

`sscanf` uses the [decimal input](#decimal-input) grammar and limits.
It returns one after storing the converted value, zero for no match,
or -1 for an empty or whitespace-only input. A failed match leaves the
destination untouched. [Native C tests](../tests/libc_calls.rs) compare
6,240 cases per configuration, including the printed length, all output
bytes and the bits obtained by scanning the floating-point output.

[The symbolic I/O checks](../proofs/number_io.py) extract parameters from
the runtime and require the surrounding code to match the modeled forms.
For any rounded exponent that fits i32 they check both precisions, notation
choice, fixed decimal places and the guard against trimming zeros from an
integer. An arbitrary destination byte checks the output window, including
the NUL, fuel consumption and unchanged memory on rejection. For a valid
scan prefix they check whitespace classification, return values and when a
64-bit store is requested. The checker also reads the signed and unsigned
integer casts and hexadecimal field widths. It checks the low 32 bits,
signed interpretation, decimal length bound and minimum four hexadecimal
digits. It requires the declared integer formats, argument types and three
literal components in order. In addition to the nine scan controls above,
fifteen solver mutations and four parser mutations must be detected.
These checks assume the standard formatting and parsing routines, iterator
semantics and the guest access and store contracts. They do not establish
floating-point rounding or all printed digits.

[The path format checks](../proofs/format_path.py) derive argument types
from the four format strings. They check exact NUL termination of the
formats, argument order and the paths through poison guards, the interpreter
and code generation. For each format, Z3 compares an arbitrary output byte
with its expected source, separator or NUL. It checks the return length,
fuel balance and absence of writes when the output charge or destination
check fails. Four parser mutations and six runtime mutations must be detected.
These checks assume successful bounded input scans, the guest lookup
contract and standard unsigned decimal conversion with 1 to 20 digits.
They treat input bytes as a snapshot and do not require UTF-8.

## Guest comparison callbacks

The LP64 ordering functions take a guest function pointer with signature
`i32 (ptr, ptr)`. The comparator must return a consistent negative, zero
or positive value for less than, equal to or greater than. Use guest
functions defined in the input module. Do not pass a host function
address. Indirect calls use the guest dispatcher's signature checks,
stack bounds and fuel budget.

- `qsort` uses in-place heapsort. It compares array elements and swaps
  their full object representations byte by byte. Keep each record,
  including padding, initialized and the whole array writable. Equal
  elements may change order. Arrays shorter than two do no work.
- `bsearch` uses a half-open interval and compares the key with a record
  in an array sorted by the same order. It returns a guest pointer to
  a matching element or null. With repeated keys, any match is valid.
  An empty array requires no comparator call.

For nontrivial operations, use a nonzero element size and an array
fitting the guest's 16 MiB bound. The helpers guard the product before
computing offsets. Normal guest accessibility checks still apply on
each access. The caller supplies the full array extent. Comparator
call counts and order may differ from a system library.

[Tests](../tests/libc_calls.rs) compare 72 seeds at two Clang optimization
levels against native execution, covering both directions, duplicate
values, empty arrays, hits, misses and fuel exhaustion. Additional IR
tests check three-byte records, oversize extents, invalid callbacks and
incompatible declarations.

### Index verification

[The Z3 replay](../proofs/order.py) reads the arithmetic, comparisons
and selections for the loop updates from the guest IR. Every obligation
checks that its domain has a witness. Six single-expression mutations
must each produce a counterexample.

- Binary search strictly shrinks any nonempty interval after a miss.
  Given a consistent sorted order, any matching index in the interval
  remains inside it after the update. The midpoint always names an element.
- Heapsort decreases the sum of its build cursor and active length on
  each outer iteration. A sift chooses an in-range, strictly larger index
  whenever it descends. A byte exchange advances to the record size.

These are local arithmetic properties over mathematical integers. The
16 MiB admission bound keeps selected indices and their doubles within
the guest word. In the extraction phase the unused predecessor of zero
can wrap, but the select discards it. The checks take the control flow,
comparison contract and loop entry conditions as premises. They do not
prove the heap invariant, sorted output, callback behavior or equivalence
of the entire generated program.

### Heap order and preservation

The [array proof](../proofs/heapsort.py) checks the following induction
over integer ranks for any fixed, consistent total preorder. Equal ranks
allow arbitrary ties. The active heap is the prefix of length h. Every
later rank dominates every earlier rank when its index is at least h.
This suffix property is initially vacuous.

1. All internal nodes lie below floor(h/2). Building in descending
   order introduces one possibly bad parent s at a time.
2. In a sift the processed edges are ordered except at the cursor r.
   When the parent of r is in the processed range it dominates the
   children of r. Swapping with the largest child preserves both
   conditions and the suffix property. At a leaf or when the cursor
   dominates that child, all processed edges are ordered.
3. Induction on the child index shows the root dominates every heap
   rank, since its parent index is strictly smaller. Moving that root
   to the end extends the suffix by one. The shortened heap satisfies
   the sift precondition at zero. With one active rank the entire
   array is ordered.
4. Swapping any two different positions preserves their combined
   multiplicity for an arbitrary rank and leaves all other positions
   untouched. Induction over swaps gives the same rank multiset.

Each preservation check asks for a counterexample at arbitrary indices,
using only finitely many instances of the incoming invariant. The solver
checks an inhabited premise and rejects mutated child choice, extraction
and swapping. The model treats completed record exchanges as atomic.
The correspondence to the LLVM control flow and byte swaps is reviewed
separately. This is not an end-to-end proof of emitted code or of the
caller's comparator.

The byte-level induction in [order.py](../proofs/order.py) extracts the
GEPs, loads, stores and successor from the guest swap loop. For two
disjoint initialized record ranges, after i iterations their first i
bytes are exchanged and all other bytes are unchanged. The initial
condition is the original memory. One iteration establishes the property
at i + 1 at an arbitrary address, including outside both records. Together
with the byte-loop exit check this gives a full record exchange on success.
This check assumes valid guest addresses, sufficient resources and the
ordinary semantics of scalar byte operations.

## Guest allocator tables

A pointer initializer in a global may name a declared LP64 malloc,
calloc, realloc or free with matching arguments and return type.
The linker gives these functions guest tokens and uses the existing
checked heap operations inside the wrappers. No host address is imported.
Indirect calls pay normal guest call and instruction costs. The
[cJSON client](cjson.md) exercises the default allocator table.

[The decimal scanner proof](../proofs/decimal.py) extracts the scanners'
decision logic from the runtime. For any byte slice and starting index
at or before its end, the digit scanner consumes the longest consecutive
run of ASCII digits. At an exponent marker it consumes an optional sign
and a nonempty run of digits or leaves the marker untouched. These
claims exclude conversion to binary floating point, guest memory
accesses and host locale conventions.

[The decimal prefix check](../proofs/decimal_prefix.py) matches the
runtime prefix body and extracts the whitespace bounds and unsupported
prefix literals. For every possible leading triple, including truncated
input, Z3 compares the ASCII case fold with the explicit spellings of
`0x`, `inf` and `nan`. Given the maximal digit runs above, a second check
accounts for whitespace, sign, decimal point and exponent. Missing
mantissa digits give zero consumption. Incomplete exponents leave their
marker unconsumed. A third check follows the returned value through the
optional end-pointer store and the final bit conversion. For a successful
parse it verifies that all 64 bits from the standard converter, including
the sign, reach the caller unchanged. A failed match returns positive zero.
The result is conditional on successful guest accesses and assumes host
conversion semantics. It does not prove rounding. Nine negative controls
include mutations that lose the sign of negative zero or negative infinity,
change the smallest positive subnormal or return negative zero on no match.

## C locale and string copies

On the x86-64 Linux GNU target, a matching declaration of
`__ctype_tolower_loc` resolves to an immutable guest pointer cell and a
384-entry C locale table. The cell addresses entry zero, after 128
negative indices. Entries -128 to -2 map to unsigned bytes, -1 stays
EOF, and only ASCII A to Z change among nonnegative indices. Both
objects count against the normal global count and byte limits.
A matching `__ctype_b_loc` declaration installs its own cell and
384-entry classification table with 16-bit flags in network byte order.
Non-ASCII input has no flags in this locale. The [inih comparison](inih.md)
checks the complete contents of both tables against glibc.
The separate tolower helper accepts the C domain of unsigned bytes and EOF.
Changing locale and replacing the pointer cell are unsupported.

The guest strcpy loop copies through the first zero byte. As for C,
the caller must supply disjoint accessible ranges. The
[transition check](../proofs/byte_steps.py) extracts its stored value,
exit predicate, increment and returned pointer. Z3 checks one iteration
at an arbitrary byte index and observes an arbitrary destination byte.
Changing any of the four extracted operations must yield a counterexample.

For strcat the same checker extracts both loops. Under the disjoint
range assumption, with a terminator in each input and space for the
combined result, the first loop advances to the original destination
terminator. The second loop starts at source index zero. For an arbitrary
observed byte, each store extends the copied prefix by one byte and
preserves the remainder of the destination. The last store appends the
source NUL and the function returns the original destination. Eight
mutations exercise search, handoff, copy, termination and return.

### Floating remainder

The exact declarations `double fmod(double, double)` and
`float fmodf(float, float)` lower to guest LLVM `frem` at the same
precision. This covers result values, including the dividend's sign
when the remainder is zero. Host errno, floating exception flags,
NaN payload identity and alternate rounding environments are outside
the guest contract.

### Reject-set scans

For the LP64 signature of strcspn, the guest reads the input until its
terminator or a matching byte in the reject set. Each new nonzero input
byte restarts the inner scan. Both loops share normal load and fuel
checks. The symbolic byte-step checker fixes the two addressing
expressions and compares termination, advancement and the next offsets
against the recurrence for arbitrary current bytes and bounded indices.
Five negative controls change the stopping predicates or increments.

[The Verus model](../proofs/span.rs) treats each input as the sequence
before its first NUL. By induction the inner loop finds exactly the bytes
present in the reject set. The outer loop returns the earliest such input
position or the input length. This result assumes initialized, terminated
inputs, unchanged memory and sufficient fuel. Correspondence to the guest
IR relies on the separate byte-step checks and review of the loop mapping.
