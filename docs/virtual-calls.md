# Single-inheritance virtual calls

[The C++ differential test](../scripts/compat-virtual.sh) uses clang++ 19
on x86-64 Linux, mold, Cargo and rustc. Set `CLANGXX` for a versioned
compiler.

```sh
scripts/compat-virtual.sh --all
```

Clang compiles one C++17 client at `-O2`, once with `-fno-rtti` and
once with `-frtti`, for native execution and to textual LLVM IR. The test passes the compiler's output
directly to Remelt. It checks that both concrete virtual tables, indirect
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

## Unobserved class descriptors

With RTTI enabled, Clang emits class descriptors that refer to external
C++ ABI vtables. On x86-64 Linux this frontend accepts a closed set of
root and acyclic single-inheritance descriptors using simple or nested
source names. It checks the name strings, parent links, slot counts,
method definitions and the exact address-point stores.

The guest exposes the method slots as a read-only array with the address
point at byte zero. Offset-to-top and type information are outside this
allocation. A negative-slot read traps. The frontend rejects direct RTTI
references, other uses of the table symbol, dynamic casts and explicit
pointer/integer conversions in this subset. The test concerns dispatch
through opaque pointers. It makes no claim about the raw representation
of object pointers or native addresses.

These cases use natural object layout. They exclude class exceptions,
virtual destructors, packed base subobjects, multiple inheritance and
virtual inheritance.
