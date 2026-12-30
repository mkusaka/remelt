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
declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1 immarg)
declare void @llvm.memmove.p0.p0.i64(ptr, ptr, i64, i1 immarg)
declare void @llvm.memset.p0.i64(ptr, i8, i64, i1 immarg)
