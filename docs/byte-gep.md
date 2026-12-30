# Byte pointer arithmetic

The guest pointer splits into an allocation ID and a signed 32-bit
offset. The interpreter and emitted Rust use the same GEP helper.
For stride one, the sign-extended index is already an i64. Add it to
the signed base with checked i64 addition, then convert the sum to i32.
Failure of either check returns the existing offset overflow trap.
If the exact sum is outside i64, it is necessarily outside i32.
Pointers are still checked on access, even after a successful GEP.

Larger strides retain the wide multiply and add. For example, wrapping
twice the minimum i64 would turn an invalid displacement into zero.
Packing the result, allocation checks and fuel costs are unchanged.

## Evidence

A local Z3 bit-vector check found no mismatch between the checked
addition and wide reference for an arbitrary 32-bit offset and 64-bit
signed displacement. The runtime regression covers signed boundaries,
negative byte indices and a non-unit stride. The Kani harness
`wide_gep_offsets_are_checked` compares strides one and eight to an
i128 reference. The Verus extractor in `proofs/address.py` includes
both branches of the runtime body after signed index interpretation.

In an isolated LLVM 19 experiment at O3, the wide and checked sums
returned a zero-extended low word or an all-ones error sentinel. Including
the return, LLVM emitted 16 versus 10 instructions for generic x86-64
and 13 versus 8 for generic AArch64. This measures a reduced IR example.
It does not predict inlined Rust or end-to-end search timing. Use the
[search comparison](positioned-search.md) to assess that separately.
