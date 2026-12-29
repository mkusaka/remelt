define i32 @inc(i32 %x) {
  %r = add i32 %x, 1
  ret i32 %r
}

define i32 @dec(i32 %x) {
  %r = sub i32 %x, 1
  ret i32 %r
}

define i32 @dispatch(i1 %up, i32 %x) {
  %p = select i1 %up, ptr @inc, ptr @dec
  %r = call i32 %p(i32 %x)
  ret i32 %r
}
