@_ZTIi = external constant ptr
@seen = internal global i8 0
declare i32 @__gxx_personality_v0(...)
declare ptr @__cxa_allocate_exception(i64)
declare void @__cxa_throw(ptr, ptr, ptr)
declare ptr @__cxa_begin_catch(ptr)
declare void @__cxa_end_catch()

define void @throw_int() {
entry:
  %object = call ptr @__cxa_allocate_exception(i64 4)
  store i32 37, ptr %object
  call void @__cxa_throw(ptr %object, ptr @_ZTIi, ptr null)
  unreachable
}

define void @relay() personality ptr @__gxx_personality_v0 {
entry:
; INSERT_BODY
}

define i8 @probe_landingpad() personality ptr @__gxx_personality_v0 {
entry:
  store i8 0, ptr @seen
  invoke void @relay() to label %bad unwind label %caught
bad:
  ret i8 0
caught:
  %pad = landingpad { ptr, i32 }
    catch ptr null
  %obj = extractvalue { ptr, i32 } %pad, 0
  %ptr = call ptr @__cxa_begin_catch(ptr %obj)
  %i = load i32, ptr %ptr
  %v = trunc i32 %i to i8
  call void @__cxa_end_catch()
  %x = load i8, ptr @seen
  %r = add i8 %v, %x
  ret i8 %r
}

define i8 @probe_resume() {
entry:
  %result = call i8 @probe_landingpad()
  ret i8 %result
}
