declare ptr @llvm.stacksave.p0()
declare void @llvm.stackrestore.p0(ptr)

define i32 @scratch(i64 %n, i32 %x) {
  %saved = call ptr @llvm.stacksave.p0()
  %a = alloca i32, i64 %n, align 4
  store i32 %x, ptr %a, align 4
  %r = load i32, ptr %a, align 4
  call void @llvm.stackrestore.p0(ptr %saved)
  ret i32 %r
}
