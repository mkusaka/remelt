@bytes = private unnamed_addr constant [5 x i8] c"A;\22B\00", align 1
@table = internal constant [2 x i16] [i16 3, i16 -2], align 2

define i8 @lookup() {
  %n = load i16, ptr @table
  %p = getelementptr [5 x i8], ptr @bytes, i64 0, i16 %n
  %r = load i8, ptr %p
  ret i8 %r
}
