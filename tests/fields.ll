define i16 @fields(i16 %x, i16 %y) {
entry:
  %a = alloca [4 x i16], align 2
  %p = getelementptr i16, ptr %a, i64 1
  %q = getelementptr i8, ptr %p, i64 2
  %alias = getelementptr i16, ptr %q, i64 -1
  store i16 %x, ptr %p
  store i16 %y, ptr %q
  %left = load i16, ptr %alias
  store i16 %y, ptr %alias
  %right = load i16, ptr %q
  %last = load i16, ptr %p
  %mix = xor i16 %left, %right
  %answer = add i16 %mix, %last
  ret i16 %answer
}
