declare <4 x i16> @llvm.usub.sat.v4i16(<4 x i16>, <4 x i16>)

define i16 @shift(ptr %p, i16 %x) {
  %a = load <4 x i16>, ptr %p, align 1
  %b = insertelement <2 x i16> poison, i16 %x, i32 0
  %c = shufflevector <2 x i16> %b, <2 x i16> poison, <4 x i32> zeroinitializer
  %d = call <4 x i16> @llvm.usub.sat.v4i16(<4 x i16> %a, <4 x i16> %c)
  store <4 x i16> %d, ptr %p, align 1
  %r = extractelement <4 x i16> %d, i32 3
  ret i16 %r
}
