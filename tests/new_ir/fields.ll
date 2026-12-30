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
define i32 @choose(i32 %x, i32 %y) {
entry:
  %a = bitcast i32 %x to b32
  %b = bitcast i32 %y to b32
  %test = icmp ult i32 %x, %y
  %first = select i1 %test, b32 %a, b32 %b
  %same = icmp eq i32 %x, %y
  br i1 %same, label %equal, label %other
equal:
  %one = bitinsert b32 %a, i8 1, i32 8
  br label %end
other:
  br label %end
end:
  %out = phi b32 [ %one, %equal ], [ %first, %other ]
  %r = bitcast b32 %out to i32
  ret i32 %r
}
