%Outer = type { i8, %Inner }
%Inner = type { i16, [4 x i32] }

define i32 @field(i64 %i) {
  %p = alloca %Outer
  %n = and i64 %i, 3
  %q = getelementptr %Outer, ptr %p, i32 0, i32 1, i32 1, i64 %n
  store i32 42, ptr %q
  %r = load i32, ptr %q
  ret i32 %r
}
