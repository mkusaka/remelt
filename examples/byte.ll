define i8 @exchange(ptr %data, i8 %replacement) {
entry:
  %old = load i8, ptr %data
  store i8 %replacement, ptr %data
  ret i8 %old
}
