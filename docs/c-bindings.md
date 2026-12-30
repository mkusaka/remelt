# Recompiling an existing C caller

The generated `bindings.py` reads selected declarations in the original
header using Clang's C11 AST. It compares the types with `signatures.txt`
from the translated module and generates inline functions with the C
types, argument order and result type. Compile the **client** with
`-include package/remelt_bindings.h`. Keep the original implementation
out of that link. The wrapper supplies the budget and storage descriptors
and calls the checked C archive. It calls `abort()` on **any** trap or
contract violation. Use the [checked interface](c-abi.md) when the process
must survive such errors.

## Example

The [fixture](../tests/bindings/host_types.h) includes signed and unsigned
integers, floats, Boolean and void calls, a fixed array, typedefs, null
arguments, overlapping copies and an interior pointer result. On LP64
Linux with Clang, mold, Python 3 and Rust, start in a fresh directory
containing the files from [tests/bindings](../tests/bindings).

```sh
clang -std=c11 -O2 -S -emit-llvm definitions.c -o definitions.ll
remelt emit definitions.ll --emit c-abi -o package
python3 package/build.py
python3 package/bindings.py host_types.h profile.json
clang -std=c11 -O2 -fuse-ld=mold -I. -include package/remelt_bindings.h \
  bound_consumer.c package/libremelt.a -pthread -ldl -lm -o consumer
./consumer
```

The [integration test](../tests/bindings.rs) compiles the same client
against native C, then against the unedited Clang IR at O0 and O2. It
exercises 256 byte inputs and all 289 source and destination starts in
a 17-byte array. It also checks rejection of bad prototypes and profiles,
and refusal to overwrite the generated header.

## Relinking an existing object

If a client is already compiled against the original header, use
`--object` to define the selected C symbols in a separate position-independent
object. Keep the client's object unchanged. In the fixture above, compile
it once without any Remelt headers. Link the wrapper object before the
library.

```sh
clang -std=c11 -O2 -c bound_consumer.c -o client.o
python3 package/bindings.py host_types.h profile.json --object
clang -fuse-ld=mold client.o package/remelt_bindings.o package/libremelt.a \
    -pthread -ldl -lm -o relinked
./relinked
```

The same wrapper object can link against the
[shared library](c-abi.md#linking-a-shared-library). The fixture tests
both combinations with the same client object used for native execution.
The generator compares externally defined symbols with the selected
names using `nm` and refuses to overwrite an existing object.

Choose ordinary application symbols under your control. Do not expose
names used by the system libraries, runtime or other linked code. Some
common allocator and memory names are rejected automatically. The
original object must use the same target, calling convention, C types
and ABI options. Replacing definitions at link time cannot redirect
calls already inlined into the client. Keep only one definition of each
symbol. This mode uses the same byte counts, budget, state and trap
policy as the inline wrappers.

## Profile

The profile is a JSON object keyed by selected function name. It can
select a subset of the header. For example, for a scalar `square` and
a function `move_bytes(dst, src, count)` returning the destination, use

```json
{
  "square": {},
  "move_bytes": {
    "bytes": {"0": {"arg": 2}, "1": {"arg": 2}},
    "result": 0,
    "fuel": 1000000
  }
}
```

- Argument positions start at zero. Every pointer needs one byte extent.
  An integer specifies a constant byte count. An object with `arg`
  selects an integer parameter containing the number of bytes. No arbitrary
  C expression is interpolated. An element count is only a byte count
  for one-byte elements. Null inputs always become guest null.
- The caller supplies the extent because an opaque pointer does not
  determine how many bytes are live. Each non-null range must contain
  that many initialized readable bytes. Pointees lacking top-level const
  must also be writable. For example, with `typedef uint8_t *Handle`,
  a parameter of type `const Handle` still points to writable bytes.
  A parameter of type `const uint8_t *` describes input bytes.
  The host must retain exclusive access throughout the call. Do not pass
  objects containing host pointers.
- Overlapping address ranges share one scratch allocation. Only mutable
  ranges are copied back. Input-only bytes outside mutable ranges must
  retain their original content. Non-overlapping ranges stay independent.
  Programs that rely on adjacency, ordering or subtraction across these
  ranges must use the explicit region interface instead. Keep combined
  extents within 16 MiB and reserve space for guest globals and frames.
- A pointer result needs a `result` argument index. A non-null result
  must be inside that argument's range or one past it. A mutable result
  requires a mutable source. The wrapper returns a pointer into the
  caller's original array. It does not transfer ownership.
- `fuel` defaults to 1,000,000 units per invocation. Calls always use
  fresh guest state. Use the session interface to retain scalar state.

## Numeric structs passed in memory

For x86-64 Linux, Clang can lower a large struct to a hidden result slot
and one or more private by-value copies. With
[these conventions](record-abi.md), both the header and object generator
can recover a flat sequence of integer, float and double fields. For
example, with `Triple shift(Triple, double)` and a three-double
`Triple`, use `{"shift": {}}`. The result storage and argument byte counts
come from the record types. The client uses ordinary C values. The
wrapper provides separate initialized spans to the checked implementation.

The generator checks the attribute positions and the sequence of
numeric field widths against the IR. C static assertions check record
size and alignment. Keep the exact original declarations and ABI options.
Integer signedness and field names are absent from the LLVM record type.
The [fixture](../tests/record_abi.rs) covers both a three-double record
and a mixed integer and floating record, including unchanged object
code relinked against the generated definitions.

This mode requires flat, naturally aligned records. By default it
rejects memory records with internal or trailing padding. If only named
field values are observable, a profile can opt into zero padding for a
function. For example, given `typedef struct { int id; double weight;
short delta; } Padded;` and `Padded adjust(Padded, int);`, use
`{"adjust":{"padding":"zero"}}`. The adapter copies each field with
`memcpy` at its checked offset into a zeroed byte array. The guest sees
zero bytes in the gaps. For a padded result, only the named fields are
copied out after a successful call.

The option applies to all padded memory records of that function.
Do not use it with code relying on raw record representations or
padding contents. Guest copies containing uninitialized bytes can
still trap during output validation. Exclude pointers, nested aggregates,
unions, arrays, bit fields, packed layouts and custom attributes. Other parameters can include
scalars and profiled data pointers. Index explicit pointers from zero
in the original C prototype, excluding the hidden result slot.
For example, `Triple combine(Triple, const double *, double *)` with
one double per pointer uses `{"combine":{"bytes":{"1":8,"2":8}}}`.
The pointers may overlap.

## Two-field register results

When Clang passes two numeric fields as separate scalar arguments or
returns them as a literal LLVM pair, the generator can restore the
C struct at the call boundary. For example, a C declaration
`Pair step(Pair value, int delta)` with `typedef struct { int n; double x; } Pair;`
takes the profile `{"step": {}}`. The generator checks each named
field offset, the overall size and alignment. It reads split arguments
by field and initializes the result span before use. Natural padding
between and after fields is supported for this register form.

Clang also combines two 8-bit, two 16-bit or two 32-bit integer fields
into one wider integer register on x86-64 Linux. The adapter handles
these dense argument and result pairs by copying the object bytes
between an unsigned word and the C record. It verifies the exact word
width against Clang and checks offsets, alignment and size. The
[upstream test](compat-records.md) calls musl `div` through an original
`div_t` prototype with two signed 32-bit fields.

Use the same trusted original declaration, target and ABI options as
the translated module. Two LLVM scalar operands alone cannot distinguish
a source struct from two scalar parameters. The generator separately
asks Clang to lower references to the selected C declarations. It
compares the resulting ABI with the actual LLVM signature before
writing the header or object. This catches mismatches between
one integer, separate scalars, a vector and cases where earlier arguments force
a record onto the stack. The check does not execute any C input.

## Verifying combined integer fields

Run `bash scripts/prove-c-buffer.sh` with Clang 19 and CBMC 6.11.0.
The [record checker](../proofs/integer_records.py) compiles a C identity
function for each pair width, translates the LLVM input, generates a
binding and includes the resulting header unchanged. CBMC checks the
actual C packing and unpacking operations. A stub replaces the checked
Rust call. It requires the exact packed input word and fuel value and
returns an independent arbitrary result and status. The caller checks
the low signed and high unsigned fields separately against shifts and
casts. A test replacement for `abort` checks a nonzero status and one
call before ending that path.

Each width requires the complete set of 27 successful properties.
Four negative controls per width must fail exactly the expected checks.
They flip a packed argument bit, corrupt the low or high result field,
or invert the status test. The scope is the inline C adapter on LP64
x86-64 with one signed and one unsigned field of equal width. The
Rust implementation, compiler correctness, linking and execution of
the real abort function remain outside these checks.

## Scope

Select only trusted inputs, a trusted compiler, and ordinary C11 function
prototypes from a guarded header. Supply additional header directories
with repeated `-I` flags to both commands. The generator embeds the
header basename only. Make the same header available to the consumer.
The wrapper checks the declaration again using C11 `_Generic`.
Macro aliases are local to that translation unit. Define
`REMELT_KEEP_NAMES` to omit aliases and call `remelt_bound_NAME` directly.
Original symbol names are not exported from the archive.

The adapter accepts the native LP64 scalar types, single data pointers
to scalar or void storage and compatible typedefs. C determines the
signedness of corresponding signless LLVM integers. The original
declaration and compiler options must match the translated definition.
An erased pointer type in LLVM cannot prove this precondition. Unsupported
signatures include other records, function pointers, multiple indirection,
volatile and atomic storage, old-style declarations and variadic calls.
The profile does not supply arbitrary native ABI or binary compatibility.
