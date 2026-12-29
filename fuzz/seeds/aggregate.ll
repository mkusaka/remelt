declare {i64, i1} @llvm.smul.with.overflow.i64(i64, i64)

define i64 @scale(i64 %x) {
  %pair = call {i64, i1} @llvm.smul.with.overflow.i64(i64 %x, i64 -1)
  %ov = extractvalue {i64, i1} %pair, 1
  %v = extractvalue {i64, i1} %pair, 0
  %safe = select i1 %ov, i64 0, i64 %v
  %new = insertvalue {i64, i1} %pair, i64 %safe, 0
  %r = extractvalue {i64, i1} %new, 0
  ret i64 %r
}
