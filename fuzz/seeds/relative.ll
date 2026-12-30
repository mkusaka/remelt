@values.rel = private unnamed_addr constant [1 x i32] [i32 trunc (i64 sub (i64 ptrtoint (ptr @x to i64), i64 ptrtoint (ptr @values.rel to i64)) to i32)], align 4
@x = private constant i16 490
declare ptr @llvm.load.relative.i64(ptr, i64)
define i16 @lookup(i64 %n) {
  %index = and i64 %n, 3
  %p = call ptr @llvm.load.relative.i64(ptr @values.rel, i64 %index)
  %v = load i16, ptr %p
  ret i16 %v
}
