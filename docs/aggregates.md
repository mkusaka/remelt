# First-class LLVM records

`insertvalue` and `extractvalue` operate on literal unpacked structs of one
through sixteen scalar fields. Each field retains its exact type, including
the distinction between an opaque pointer, an integer and an IEEE value of
equal width. The field selector must be a single in-range constant index.
The frontend accepts an earlier dominating record definition, a typed
constant list, `zeroinitializer` or a `poison` seed. An insertion creates a
new value. It leaves all other fields and the original record unchanged.
An explicit poison field may be overwritten, but extracting it is rejected.

A record `phi` accepts earlier record definitions, constant records and
`zeroinitializer` with fully initialized fields. Each incoming definition
must dominate the corresponding predecessor edge. Lowering creates one
scalar PHI for each field and charges the extra incoming edges to the
expansion budget. The [exception test](../tests/exceptions.rs) exercises
merged `{ ptr, i32 }` records from several landing pads in optimized code.

This is an SSA representation with no byte layout. Named aggregates,
nested fields, arrays, forward record references and general record
parameters and returns remain unsupported. A separate
[numeric pair lowering](record-abi.md#two-field-register-results)
supports typed loads, stores, calls and returns on x86-64 Linux. Records and
vectors share the module budget of 65,536 additional scalar instructions
and the per-function limit of 16,384 registers.

## Integer overflow intrinsics

The `llvm.*.with.overflow.iN` family supports uadd, usub, umul, sadd,
ssub and smul. Each call requires two matching iN operands and returns
`{ iN, i1 }` for N from 1 through 64. The first field wraps at that width.
For unsigned inputs a and b, the addition flag tests whether the wrapped
sum is below a. The subtraction flag tests whether a is below b.
Multiplication compares a against the largest representable value divided
by max(b, 1). With b equal to zero that bound is the largest possible a,
so division is defined and the flag is false. Vector variants remain
outside this subset.

Signed addition overflows when the result sign differs from both operands.
Subtraction requires opposite operand signs and a result sign different
from the first operand. Signed multiplication compares unsigned magnitudes
using the bound appropriate to the product sign. A negative result permits
one additional unit of magnitude. Using unsigned absolute values keeps
the magnitude of the signed minimum representable. Dividing the bound
by max(abs(b), 1) avoids both division by zero and signed minimum divided
by minus one. The latter product wraps to the minimum and sets the flag.

[Record tests](../tests/aggregates.rs) compare both result fields against
a 128-bit reference before and after optimization at seven unsigned and
eleven signed widths. Signed inputs are exhaustive for i1 through i5.
They also check independent record versions and reject malformed shapes.
In a separate Linux x86-64 run, Clang 19.1.7 at -Os emitted all three
intrinsics for C unsigned long long overflow builtins. Each function
returned 123 on overflow and the arithmetic result otherwise. Compiled
generated Rust matched native Clang -O2 in 300 comparisons using all
ordered pairs of 0, 1, 2, 3, 42, 2^32−1, 2^32, 2^63, 2^64−2 and 2^64−1.

The signed i64 probe compiled add, subtract and multiply builtins at -Os
with Clang 19.1.7. A third argument selected the wrapped value or the
overflow flag. Compiled generated Rust agreed with native Clang -O2 in
726 comparisons. The 11 inputs were the two smallest and two largest
signed values, zero, and both signs of 1, 2 and 2^32. Every ordered pair
was tested, including the minimum multiplied by minus one in both orders.
