target triple = "x86_64-pc-linux-gnu"
%triple = type { i64, i64, i64 }
define void @copy(ptr sret(%triple) align 8 %dst, ptr byval(%triple) align 8 %src) {
  call void @llvm.memcpy.p0.p0.i64(ptr %dst, ptr %src, i64 24, i1 false)
  ret void
}
declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1 immarg)
