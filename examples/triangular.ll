define i64 @triangular(i64 %n) {
entry:
  br label %loop
loop:
  %i = phi i64 [ %n, %entry ], [ %dec, %step ]
  %acc = phi i64 [ 0, %entry ], [ %next, %step ]
  %done = icmp eq i64 %i, 0
  br i1 %done, label %end, label %step
step:
  %next = add i64 %acc, %i
  %dec = sub i64 %i, 1
  br label %loop
end:
  ret i64 %acc
}
