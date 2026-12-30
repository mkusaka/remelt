define double @fmod(double %a, double %b) {
entry:
  %r = frem double %a, %b
  ret double %r
}
define float @fmodf(float %a, float %b) {
entry:
  %r = frem float %a, %b
  ret float %r
}
define i32 @tolower(i32 %c) {
entry:
  %delta = sub i32 %c, 65
  %capital = icmp ult i32 %delta, 26
  %small = add i32 %c, 32
  %result = select i1 %capital, i32 %small, i32 %c
  ret i32 %result
}
define ptr @memcpy(ptr %d, ptr %s, i64 %n) {
entry:
  call void @llvm.memcpy.p0.p0.i64(ptr %d, ptr %s, i64 %n, i1 false)
  ret ptr %d
}
define ptr @memmove(ptr %d, ptr %s, i64 %n) {
entry:
  call void @llvm.memmove.p0.p0.i64(ptr %d, ptr %s, i64 %n, i1 false)
  ret ptr %d
}
define ptr @memset(ptr %d, i32 %c, i64 %n) {
entry:
  %v = trunc i32 %c to i8
  call void @llvm.memset.p0.i64(ptr %d, i8 %v, i64 %n, i1 false)
  ret ptr %d
}
define ptr @strcat(ptr %d, ptr %s) {
entry:
  br label %find
find:
  %p = phi ptr [ %d, %entry ], [ %next, %step ]
  %x = load i8, ptr %p
  %empty = icmp eq i8 %x, 0
  br i1 %empty, label %copy, label %step
step:
  %next = getelementptr i8, ptr %p, i64 1
  br label %find
copy:
  %i = phi i64 [ 0, %find ], [ %j, %advance ]
  %src = getelementptr i8, ptr %s, i64 %i
  %dst = getelementptr i8, ptr %p, i64 %i
  %c = load i8, ptr %src
  store i8 %c, ptr %dst
  %done = icmp eq i8 %c, 0
  br i1 %done, label %end, label %advance
advance:
  %j = add i64 %i, 1
  br label %copy
end:
  ret ptr %d
}
define ptr @strcpy(ptr %d, ptr %s) {
entry:
  br label %copy
copy:
  %i = phi i64 [ 0, %entry ], [ %next, %step ]
  %src = getelementptr i8, ptr %s, i64 %i
  %dst = getelementptr i8, ptr %d, i64 %i
  %c = load i8, ptr %src
  store i8 %c, ptr %dst
  %done = icmp eq i8 %c, 0
  br i1 %done, label %end, label %step
step:
  %next = add i64 %i, 1
  br label %copy
end:
  ret ptr %d
}
define ptr @strdup(ptr %a) {
entry:
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %next, %loop ]
  %p = getelementptr i8, ptr %a, i64 %i
  %x = load i8, ptr %p
  %next = add i64 %i, 1
  %zero = icmp eq i8 %x, 0
  br i1 %zero, label %copy, label %loop
copy:
  %d = call ptr @malloc(i64 %next)
  %missing = icmp eq ptr %d, null
  br i1 %missing, label %done, label %write
write:
  call void @llvm.memcpy.p0.p0.i64(ptr %d, ptr %a, i64 %next, i1 false)
  br label %done
done:
  ret ptr %d
}
define i64 @strlen(ptr %a) {
entry:
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %next, %step ]
  %p = getelementptr i8, ptr %a, i64 %i
  %x = load i8, ptr %p
  %zero = icmp eq i8 %x, 0
  br i1 %zero, label %done, label %step
step:
  %next = add i64 %i, 1
  br label %loop
done:
  ret i64 %i
}
define i64 @strnlen(ptr %a, i64 %n) {
entry:
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %next, %step ]
  %end = icmp eq i64 %i, %n
  br i1 %end, label %done, label %read
read:
  %p = getelementptr i8, ptr %a, i64 %i
  %x = load i8, ptr %p
  %zero = icmp eq i8 %x, 0
  br i1 %zero, label %done, label %step
step:
  %next = add i64 %i, 1
  br label %loop
done:
  ret i64 %i
}
define i32 @memcmp(ptr %a, ptr %b, i64 %n) {
entry:
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %next, %step ]
  %end = icmp eq i64 %i, %n
  br i1 %end, label %done, label %read
read:
  %p = getelementptr i8, ptr %a, i64 %i
  %x = load i8, ptr %p
  %q = getelementptr i8, ptr %b, i64 %i
  %y = load i8, ptr %q
  %diff = icmp ne i8 %x, %y
  br i1 %diff, label %different, label %same
different:
  %l = zext i8 %x to i32
  %r = zext i8 %y to i32
  %d = sub i32 %l, %r
  ret i32 %d
same:
  br label %step
step:
  %next = add i64 %i, 1
  br label %loop
done:
  ret i32 0
}
define i32 @bcmp(ptr %a, ptr %b, i64 %n) {
entry:
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %next, %step ]
  %end = icmp eq i64 %i, %n
  br i1 %end, label %done, label %read
read:
  %p = getelementptr i8, ptr %a, i64 %i
  %x = load i8, ptr %p
  %q = getelementptr i8, ptr %b, i64 %i
  %y = load i8, ptr %q
  %diff = icmp ne i8 %x, %y
  br i1 %diff, label %different, label %same
different:
  %l = zext i8 %x to i32
  %r = zext i8 %y to i32
  %d = sub i32 %l, %r
  ret i32 %d
same:
  br label %step
step:
  %next = add i64 %i, 1
  br label %loop
done:
  ret i32 0
}
define i32 @strcmp(ptr %a, ptr %b) {
entry:
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %next, %step ]
  %p = getelementptr i8, ptr %a, i64 %i
  %x = load i8, ptr %p
  %q = getelementptr i8, ptr %b, i64 %i
  %y = load i8, ptr %q
  %diff = icmp ne i8 %x, %y
  br i1 %diff, label %different, label %same
different:
  %l = zext i8 %x to i32
  %r = zext i8 %y to i32
  %d = sub i32 %l, %r
  ret i32 %d
same:
  %zero = icmp eq i8 %x, 0
  br i1 %zero, label %done, label %step
step:
  %next = add i64 %i, 1
  br label %loop
done:
  ret i32 0
}
define i32 @strncmp(ptr %a, ptr %b, i64 %n) {
entry:
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %next, %step ]
  %end = icmp eq i64 %i, %n
  br i1 %end, label %done, label %read
read:
  %p = getelementptr i8, ptr %a, i64 %i
  %x = load i8, ptr %p
  %q = getelementptr i8, ptr %b, i64 %i
  %y = load i8, ptr %q
  %diff = icmp ne i8 %x, %y
  br i1 %diff, label %different, label %same
different:
  %l = zext i8 %x to i32
  %r = zext i8 %y to i32
  %d = sub i32 %l, %r
  ret i32 %d
same:
  %zero = icmp eq i8 %x, 0
  br i1 %zero, label %done, label %step
step:
  %next = add i64 %i, 1
  br label %loop
done:
  ret i32 0
}
define ptr @memchr(ptr %a, i32 %c, i64 %n) {
entry:
  %key = trunc i32 %c to i8
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %next, %step ]
  %end = icmp eq i64 %i, %n
  br i1 %end, label %done, label %read
read:
  %p = getelementptr i8, ptr %a, i64 %i
  %x = load i8, ptr %p
  %hit = icmp eq i8 %x, %key
  br i1 %hit, label %match, label %same
match:
  ret ptr %p
same:
  br label %step
step:
  %next = add i64 %i, 1
  br label %loop
done:
  ret ptr null
}
define ptr @strchr(ptr %a, i32 %c) {
entry:
  %key = trunc i32 %c to i8
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %next, %step ]
  %p = getelementptr i8, ptr %a, i64 %i
  %x = load i8, ptr %p
  %hit = icmp eq i8 %x, %key
  br i1 %hit, label %match, label %same
match:
  ret ptr %p
same:
  %zero = icmp eq i8 %x, 0
  br i1 %zero, label %done, label %step
step:
  %next = add i64 %i, 1
  br label %loop
done:
  ret ptr null
}
define ptr @strrchr(ptr %a, i32 %c) {
entry:
  %key = trunc i32 %c to i8
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %next, %step ]
  %last = phi ptr [ null, %entry ], [ %best, %step ]
  %p = getelementptr i8, ptr %a, i64 %i
  %x = load i8, ptr %p
  %hit = icmp eq i8 %x, %key
  %best = select i1 %hit, ptr %p, ptr %last
  %zero = icmp eq i8 %x, 0
  br i1 %zero, label %done, label %step
step:
  %next = add i64 %i, 1
  br label %loop
done:
  ret ptr %best
}
define i64 @strcspn(ptr %a, ptr %reject) {
entry:
  br label %outer
outer:
  %i = phi i64 [ 0, %entry ], [ %next, %step ]
  %p = getelementptr i8, ptr %a, i64 %i
  %x = load i8, ptr %p
  %end = icmp eq i8 %x, 0
  br i1 %end, label %done, label %inner
inner:
  %j = phi i64 [ 0, %outer ], [ %more, %advance ]
  %q = getelementptr i8, ptr %reject, i64 %j
  %y = load i8, ptr %q
  %hit = icmp eq i8 %x, %y
  br i1 %hit, label %done, label %advance
advance:
  %more = add i64 %j, 1
  %last = icmp eq i8 %y, 0
  br i1 %last, label %step, label %inner
step:
  %next = add i64 %i, 1
  br label %outer
done:
  ret i64 %i
}
declare ptr @malloc(i64)
declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1 immarg)
declare void @llvm.memmove.p0.p0.i64(ptr, ptr, i64, i1 immarg)
declare void @llvm.memset.p0.i64(ptr, i8, i64, i1 immarg)
