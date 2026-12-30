define i8 @route(ptr %buffer, i32 %n) {
  %next = getelementptr i8, ptr %buffer, i64 1
  %left = insertelement <2 x ptr> zeroinitializer, ptr %buffer, i32 0
  %pair = insertelement <2 x ptr> %left, ptr %next, i32 1
  %mask = icmp ne <2 x ptr> %pair, zeroinitializer
  %chosen = select <2 x i1> %mask, <2 x ptr> %pair, <2 x ptr> zeroinitializer
  %i = and i32 %n, 1
  %p = extractelement <2 x ptr> %chosen, i32 %i
  %byte = load i8, ptr %p
  ret i8 %byte
}
