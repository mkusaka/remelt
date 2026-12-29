declare ptr @calloc(i64, i64)
declare ptr @realloc(ptr, i64)
declare void @free(ptr)

define i32 @roundtrip(i32 %x) {
  %a = call noalias ptr @calloc(i64 1, i64 4)
  store i32 %x, ptr %a
  %b = call ptr @realloc(ptr %a, i64 8)
  %y = load i32, ptr %b
  call void @free(ptr %b)
  ret i32 %y
}
