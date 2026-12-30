# Clang record parameters in memory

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
- Direct calls must match the attribute and named type of each argument.
  Indirect calls restrict candidate functions by the same convention.
  Ordinary opaque pointers remain distinct from either convention.

Use named, supported LLVM storage types with an explicit x86-64 Linux
target triple, fixed arguments and the C calling convention. Trusted
input must satisfy native alignment, dereferenceability, no-alias and
lifetime requirements. Non-leading return slots, literal record
attributes, platform-specific conventions, first-class record arguments
and record returns in registers are outside this mode. The checked
header uses spans for both pointer positions. Do not cast this function
to the original source prototype.

Clang may use a global initializer as the source for a by-value copy.
Naturally dense named records support explicit ordered integer and
floating-point initializers. Every field must match the declared type.
Padding, nested records, pointers and arrays are excluded from this
initializer syntax. The runtime still enforces read-only storage.
