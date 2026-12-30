define i32 @put(i32 %source, i8 %payload, i32 %offset) {
  %raw = bitcast i32 %source to b32
  %index = and i32 %offset, 31
  %changed = bitinsert b32 %raw, i8 %payload, i32 %index
  %result = bitextract i32, b32 %changed, i32 0
  %valid = icmp ult i32 %index, 25
  %safe = select i1 %valid, i32 %result, i32 %source
  ret i32 %safe
}
