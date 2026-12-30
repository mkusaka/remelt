# Single-inheritance virtual calls

[The C++ differential test](../scripts/compat-virtual.sh) uses clang++ 19
on x86-64 Linux, mold, Cargo and rustc. Set `CLANGXX` for a versioned
compiler.

```sh
scripts/compat-virtual.sh --all
```

Clang compiles one C++17 client at `-O2` for native execution and textual
LLVM IR. The five configurations disable RTTI, compare a dynamic type
with named classes, compare two dynamic types, downcast base pointers
and recover complete object addresses. The two cast tests and the
comparison of dynamic types also run at `-O0`, giving eight configurations. The test passes the
compiler's output directly to Remelt. It checks that both concrete virtual tables, indirect
calls and direct calls to both overrides are present in that IR.

An abstract base stores a signed long and exposes two virtual methods.
One concrete class inherits the state update. The other overrides
it through an intermediate abstract class. Both implement their own arithmetic operation. The dispatcher uses
a base reference selected at run time, calls both virtual slots and
then calls the first slot again after the state change. The caller
also invokes both concrete operations directly. Across 306 cases per setting, the
test compares the return bits, both state bytes, the object selector
and a sentinel with the native build. The four executions are the
interpreter and generated Rust, each before and after optimization.

The parser accepts `comdat any` declarations and local-resolution
`linkonce_odr` constants in an already linked module. Table entries
use ordinary immutable global arrays of guest function tokens.
An inbounds byte GEP with an `inrange` annotation is accepted only for
an immediate address point whose relative interval covers the whole
immutable allocation exactly. Calls still go through the ordinary
signature and target checks. The parser does not synthesize a method
from a mangled name.

## Class descriptors and type identity

With RTTI enabled, Clang emits class descriptors that refer to external
C++ ABI vtables. On x86-64 Linux this frontend accepts a closed set of
root and acyclic single-inheritance descriptors using simple or nested
source names. It checks the name strings, parent links, slot counts,
method definitions and the exact address-point stores.

Without a recognized comparison or cast, the guest exposes
only the method slots as a read-only array. The address point is byte zero and a
negative-slot read traps.

The named comparison test compares `typeid(r)` with two concrete types
using equality, inequality and descriptor address identity. When Clang compares
a descriptor or name pointer with a named class, the frontend retains the complete
read-only table, including the zero offset-to-top and descriptor pointer.
The address point is then byte 16. Descriptors refer to the checked name
strings and, for derived classes, to the parent descriptor. The guest
executes the emitted pointer comparisons and libstdc++'s `strcmp` fallback.

Two distinct zero-length guest allocations stand for the external ABI
address points. Their identities can be compared, but reading through
either pointer traps. The frontend rejects direct accesses to external
vtables and explicit pointer/integer conversions. The
comparison checks class identities within a closed guest module and does
not expose the host ABI or native addresses.

The dynamic comparison test uses two independent base references.
The selected objects have equal or different concrete types and always
occupy different storage. Within a function the frontend recognizes
Clang's loads from the address point minus eight and, for name access,
from the descriptor plus eight. At `-O0` the descriptor load uses
pointer index minus one, and the comparison uses the qualified
`std::type_info` record in libstdc++'s equality operator. A pointer equality or inequality on two
such descriptors or two such names retains the table headers even without
a named reference. A comparison of ordinary vptrs or a descriptor with
a name does not enable this behavior. The original loads and comparisons
still execute under the guest memory and fuel checks.

These cases use natural object layout. They exclude class exceptions,
virtual destructors, packed base subobjects, multiple inheritance and
virtual inheritance.

## Unoptimized constructors

At `-O0` the constructor chain writes the abstract base table before
the derived one. Clang spells the address point as element two of a
pointer array. The frontend checks the complete array length, field
indices and relative interval before using byte 16. For abstract
slots it requires the matching `__cxa_pure_virtual` declaration.
A call to such a slot traps through the signature check or an
unreachable guest instruction. The frontend rejects direct references
outside the declaration and table entries.

## Complete object addresses

For `dynamic_cast<void*>(p)`, Clang reads a signed 64-bit offset from
the address point minus 16 bytes and adds it to the original object
pointer. The unoptimized form indexes by minus two 64-bit elements. The frontend retains the table header when that offset feeds
a byte GEP on the same object. The offset is zero for these validated
single-inheritance tables. The test compares each result with the
concrete object addresses and checks null inputs separately.

## Pointer downcasts

For final targets Clang compares an object's virtual pointer with the
exact address point of a known table. For other targets the frontend
accepts direct calls to the Itanium `__dynamic_cast` helper with two
named descriptors. A zero offset hint requires a strict descendant
target in the validated single-inheritance forest. The `-2` hint
requires two distinct types, neither an ancestor of the other.
Such a cast must fail because a single chain cannot contain both.

A [guest helper](../src/class-cast.ll) walks that object's descriptor
chain. On success it returns the same pointer, since all supported bases
are public and at offset zero. A failed cast returns null. All loads,
branches and calls use the normal guest memory, stack and fuel checks.
The native comparison includes both final classes and an intermediate
abstract class. Successful intermediate casts call an override that
updates the original object. An unrelated target checks the failure
path. Zero inputs exercise the null path.
Reference casts that throw, cross-casts, nonzero adjustments and external
or multiple-inheritance descriptors are outside this subset.

The [Z3 induction](../proofs/class_cast.py) extracts the guest helper's
branch predicates, table offsets and return values. Given a valid object,
a distinct descriptor for each node and a target below the source
or absent from the chain, each
step either returns the required pointer or moves one node closer to the
source without skipping a match. Nine negative controls alter the guards,
loads or results. This check assumes the validated ABI layout, successful
guest memory accesses and sufficient fuel. It excludes the frontend's
validation and the separate final-class address comparison.
