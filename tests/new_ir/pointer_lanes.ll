define i32 @probe(i32 %x) {
entry:
  %p = alloca i32
  %q = alloca i32
  store i32 37, ptr %p
  store i32 91, ptr %q
  %first = insertelement <2 x ptr> zeroinitializer, ptr %p, i32 0
  %pair = insertelement <2 x ptr> %first, ptr %q, i32 1
  %reverse = shufflevector <2 x ptr> %pair, <2 x ptr> %pair, <2 x i32> <i32 3, i32 0>
  %cond = trunc i32 %x to i1
  %chosen = select i1 %cond, <2 x ptr> %reverse, <2 x ptr> %pair
  %m = trunc i32 %x to i2
  %mask = bitcast i2 %m to <2 x i1>
  %v = select <2 x i1> %mask, <2 x ptr> %chosen, <2 x ptr> %reverse
  %flag = icmp ult i32 %x, 128
  br i1 %flag, label %left, label %right
left:
  br label %end
right:
  br label %end
end:
  %vec = phi <2 x ptr> [ %v, %left ], [ %chosen, %right ]
  %idx = lshr i32 %x, 2
  %lane = and i32 %idx, 1
  %address = extractelement <2 x ptr> %vec, i32 %lane
  %word = load i32, ptr %address
  ret i32 %word
}
