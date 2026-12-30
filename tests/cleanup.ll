declare i32 @__gcc_personality_v0(...)
define i64 @step(i64 %x, i64 %delta) {
  %r = add i64 %x, %delta
  ret i64 %r
}
define i64 @choose(i1 %flag, i64 %x) personality ptr @__gcc_personality_v0 {
entry:
  br i1 %flag, label %left, label %right
left:
  %a = invoke i64 @step(i64 %x, i64 1) to label %join unwind label %cleanup
right:
  %b = invoke i64 @step(i64 %x, i64 -1) to label %join unwind label %cleanup
join:
  %result = phi i64 [ %a, %left ], [ %b, %right ]
  ret i64 %result
cleanup:
  %ex = landingpad { ptr, i32 } cleanup
  resume { ptr, i32 } %ex
}
