target datalayout = "e-p:64:64-i64:64"
target triple = "x86_64-pc-linux-gnu"
define i32 @bits(i32 %x, i8 %value, i32 %off) {
  %b = bitcast i32 %x to b32
  %c = bitinsert b32 %b, i8 %value, i32 %off
  %d = bitextract i32, b32 %c, i32 0
  ret i32 %d
}
define i8 @extract(i32 %x, i32 %off) {
  %b = bitcast i32 %x to b32
  %v = bitextract i8, b32 %b, i32 %off
  ret i8 %v
}
define i32 @safe(i32 %x, i8 %value, i32 %off) {
  %b = bitcast i32 %x to b32
  %c = bitinsert b32 %b, i8 %value, i32 %off
  %d = bitextract i32, b32 %c, i32 0
  %ok = icmp ule i32 %off, 24
  %r = select i1 %ok, i32 %d, i32 %x
  ret i32 %r
}
define i32 @floats(i32 %x) {
  %b = bitcast i32 %x to b32
  %f = bitextract float, b32 %b, i32 0
  %d = bitinsert b32 %b, float %f, i32 0
  %r = bitcast b32 %d to i32
  ret i32 %r
}
