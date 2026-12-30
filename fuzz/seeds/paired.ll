define i32 @cycle(i32 %x, i32 %y) {
entry:
  br label %next
next:
  %a = phi i32 [ %x, %entry ], [ %b, %next ]
  %b = phi i32 [ %y, %entry ], [ %a, %next ]
  %n = phi i32 [ 0, %entry ], [ %inc, %next ]
  %inc = add i32 %n, 1
  %again = icmp ult i32 %inc, 5
  br i1 %again, label %next, label %end
end:
  ret i32 %b
}
