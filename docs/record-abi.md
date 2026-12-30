# Clang record parameters and results

On x86-64 Linux, Clang lowers many large C structs to LLVM pointers
carrying a calling-convention attribute. A three-double vector is one
example. See the [differential fixture](../tests/record_abi.rs) for the
C source and the checks at O0 and O2.

- A leading `ptr sret(%T)` argument names caller-owned result storage.
  The LLVM function must return void. Provide a live, writable output
  area of the complete record size.
- Each `ptr byval(%T)` argument supplies a readable record. Before
  executing the body, the callee allocates a separate guest record and
  copies the entire object representation, including padding and byte
  initialization state. All uses in the body see the private copy.
  The normal frame restore reclaims it. Allocation and copying use the
  usual memory and fuel checks.
  This also applies to fixed `fastcc` by-value arguments. The function
  and its callers must agree on the convention. Hidden return slots
  still require the ordinary C convention.
- Direct calls must match the attribute and named type of each argument.
  Indirect calls restrict candidate functions by the same convention.
  Ordinary opaque pointers remain distinct from either convention.

Use named, supported LLVM storage types with an explicit x86-64 Linux
target triple, fixed arguments and the C calling convention. Trusted
input must satisfy native alignment, dereferenceability, no-alias and
lifetime requirements. Non-leading return slots, literal record
attributes, platform-specific conventions and first-class record arguments
are outside this mode. The checked
header uses spans for both pointer positions. Do not cast this function
to the original source prototype.

Clang may use a global initializer as the source for a by-value copy.
Global arrays can contain named records or naturally aligned literal
records. Every element must use the same named type or the same ordered
field types, respectively. A matching byte size alone is insufficient.
Integer, floating-point, pointer and fixed scalar array fields use
the guest layout. A named record can also contain named record fields.
Layout padding and zero-initialized entries use zero bytes. The runtime
still enforces read-only storage for constant tables. The [layout tests](../tests/layout_limits.rs)
include a table with a callable guest function pointer and a null entry.

## Two-field register results

A direct or indirect guest call may return a literal pair such as `{ i32, double }`.
The frontend accepts two natural i8, i16, i32, i64, float or double
fields. It preserves their order and checks both types on calls,
returns, loads and stores. Field access follows the selected natural
layout. Padding is never read as a field. This mode requires the
x86-64 Linux C convention and fixed arguments.

The lowered function takes a leading guest result pointer and returns
void. A caller reuses one 16-byte scratch area in its own frame. It
loads each result into two scalar registers before the next call.
Recursion receives a fresh frame. The checked host interface takes a
writable result span first. Use the [typed adapters](c-bindings.md)
to retain the original C prototype.

The differential test uses direct and indirect calls taking and
returning `struct { int n; double x; }`. It checks both calls' results
against native Clang at O0 and O2. A separate test covers the reversed
field order, short output storage, discarded results and incompatible
callbacks. The dispatcher accepts at most 64 matching targets with
the same arguments, passing conventions and ordered pair result.
Packed fields, vectors, general multi-register classification and
cross-target ABI conversion remain outside this mode.
