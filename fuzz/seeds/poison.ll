define i8 @choice(i1 %c) {
entry:
  br i1 %c, label %good, label %join
good:
  br label %join
join:
  %p = phi i8 [ poison, %entry ], [ 9, %good ]
  %f = freeze i8 %p
  %r = select i1 %c, i8 %p, i8 %f
  ret i8 %r
}
