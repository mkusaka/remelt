target triple = "x86_64-pc-windows-msvc"
; INSERT_RTTI

@seen = internal global i8 0
declare i32 @__CxxFrameHandler3(...)
declare void @_CxxThrowException(ptr, ptr)

define void @remelt_throw_int() {
entry:
%object = alloca i32
store i32 37, ptr %object
call void @_CxxThrowException(ptr %object, ptr @_TI1H)
unreachable
}

define void @relay() personality ptr @__CxxFrameHandler3 {
entry:
; INSERT_CLEANUP
}

define i8 @dispatch() personality ptr @__CxxFrameHandler3 {
entry:
%dest = alloca i32
store i8 0, ptr @seen
; INSERT_CATCH
}

define i8 @probe_cleanupret() {
%r = call i8 @dispatch()
ret i8 %r
}
define i8 @probe_cleanuppad() {
%r = call i8 @dispatch()
ret i8 %r
}
define i8 @probe_catchret() {
%r = call i8 @dispatch()
ret i8 %r
}
define i8 @probe_catchswitch() {
%r = call i8 @dispatch()
ret i8 %r
}
define i8 @probe_catchpad() {
%r = call i8 @dispatch()
ret i8 %r
}
