declare void @llvm.va_start(ptr)
declare void @llvm.va_end(ptr)

define i8 @read_one(i32 %fixed, ...) {
entry:
  %ap = alloca [24 x i8], align 8
  call void @llvm.va_start(ptr %ap)
  ; INSERT_BODY
}

define i8 @probe_va_arg() {
entry:
  %result = call i8 (i32, ...) @read_one(i32 0, i64 42)
  ret i8 %result
}
