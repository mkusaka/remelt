target datalayout = "e-p:64:64-i64:64"
target triple = "x86_64-pc-linux-gnu"
declare i64 @llvm.smulh.i64(i64, i64)
declare i64 @llvm.umulh.i64(i64, i64)
declare <2 x i32> @llvm.smulh.v2i32(<2 x i32>, <2 x i32>)
declare <2 x i32> @llvm.umulh.v2i32(<2 x i32>, <2 x i32>)

define i64 @signed_high(i64 %a, i64 %b) {
  %r = call i64 @llvm.smulh.i64(i64 %a, i64 %b)
  ret i64 %r
}

define i64 @unsigned_high(i64 %a, i64 %b) {
  %r = call i64 @llvm.umulh.i64(i64 %a, i64 %b)
  ret i64 %r
}

define i64 @signed_pair(i64 %x, i64 %y) {
  %a = bitcast i64 %x to <2 x i32>
  %b = bitcast i64 %y to <2 x i32>
  %r = call <2 x i32> @llvm.smulh.v2i32(<2 x i32> %a, <2 x i32> %b)
  %out = bitcast <2 x i32> %r to i64
  ret i64 %out
}

define i64 @unsigned_pair(i64 %x, i64 %y) {
  %a = bitcast i64 %x to <2 x i32>
  %b = bitcast i64 %y to <2 x i32>
  %r = call <2 x i32> @llvm.umulh.v2i32(<2 x i32> %a, <2 x i32> %b)
  %out = bitcast <2 x i32> %r to i64
  ret i64 %out
}
