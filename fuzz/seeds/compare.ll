declare i8 @llvm.scmp.i8.i32(i32, i32)
declare i2 @llvm.ucmp.i2.i64(i64, i64)
define i8 @order(i32 %x, i32 %y, i64 %a, i64 %b) {
  %s = call i8 @llvm.scmp.i8.i32(i32 %x, i32 %y)
  %u = call i2 @llvm.ucmp.i2.i64(i64 %a, i64 %b)
  %r = sext i2 %u to i8
  %v = add i8 %s, %r
  ret i8 %v
}
