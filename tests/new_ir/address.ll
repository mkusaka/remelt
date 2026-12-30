target datalayout = "e-p:64:64-p1:64:64-i64:64"
target triple = "x86_64-pc-linux-gnu"
define i64 @distance(ptr %p, i32 %n) {
  %q = getelementptr i8, ptr %p, i32 %n
  %a = ptrtoaddr ptr %p to i64
  %b = ptrtoaddr ptr %q to i64
  %d = sub i64 %b, %a
  ret i64 %d
}
