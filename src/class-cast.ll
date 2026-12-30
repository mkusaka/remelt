define ptr @__dynamic_cast(ptr %object, ptr %source, ptr %target, i64 %offset) {
entry:
  %missing = icmp eq ptr %object, null
  br i1 %missing, label %fail, label %lookup
lookup:
  %vptr = load ptr, ptr %object
  %cell = getelementptr inbounds i8, ptr %vptr, i64 -8
  %info = load ptr, ptr %cell
  br label %walk
walk:
  %current = phi ptr [ %info, %lookup ], [ %parent, %next ]
  %hit = icmp eq ptr %current, %target
  br i1 %hit, label %success, label %step
step:
  %kind = load ptr, ptr %current
  %derived = icmp eq ptr %kind, @_ZTVN10__cxxabiv120__si_class_type_infoE
  %more = icmp ne ptr %current, %source
  %again = and i1 %derived, %more
  br i1 %again, label %next, label %fail
next:
  %base = getelementptr inbounds i8, ptr %current, i64 16
  %parent = load ptr, ptr %base
  br label %walk
success:
  ret ptr %object
fail:
  ret ptr null
}
