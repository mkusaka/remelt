%Entry = type { i8, i32 }
@slots = internal constant [1 x ptr] [ptr @entries]
@entries = dso_local constant [2 x %Entry] [%Entry zeroinitializer, %Entry { i8 2, i32 42 }]
define i32 @lookup() {
  %v = load i32, ptr getelementptr (%Entry, ptr getelementptr ([2 x %Entry], ptr @entries, i64 0, i64 1), i32 0, i32 1)
  ret i32 %v
}
