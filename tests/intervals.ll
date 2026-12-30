target triple = "x86_64-pc-linux-gnu"
@a = private constant [4 x i8] c"abc\00"
@b = private constant [2 x i8] c"x\00"
declare i64 @strlen(ptr)
define i1 @disjoint(ptr %a, ptr %b) {
entry:
  %n = call i64 @strlen(ptr %a)
  %m = call i64 @strlen(ptr %b)
  %ea = getelementptr inbounds i8, ptr %a, i64 %n
  %x = icmp ult ptr %ea, %b
  %eb = getelementptr inbounds i8, ptr %b, i64 %m
  %y = icmp ult ptr %eb, %a
  %ok = select i1 %x, i1 true, i1 %y
  ret i1 %ok
}
define i1 @probe() {
  %v = call i1 @disjoint(ptr @a, ptr @b)
  ret i1 %v
}
