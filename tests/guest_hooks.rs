#![forbid(unsafe_code)]

use remelt::{interpreter::run, opt, parser::parse};

const ASSUME: &str = "declare void @llvm.assume(i1)
define i32 @probe(i32 %a) {
  %cond = icmp ne i32 %a, 0
  call void @llvm.assume(i1 noundef %cond) #1
  ret i32 %a
}";

#[test]
fn assumptions_require_defined_true_conditions() {
    let mut m = parse(ASSUME).unwrap();
    for _ in 0..2 {
        assert_eq!(run(&m, "probe", &[7], 100), Ok(7));
        assert!(run(&m, "probe", &[0], 100).is_err());
        opt::fold(&mut m);
    }
    let poisoned = ASSUME.replace(
        "%cond = icmp ne i32 %a, 0",
        "%b = shl i32 0, %a\n  %cond = icmp eq i32 %b, 0",
    );
    assert!(run(&parse(&poisoned).unwrap(), "probe", &[u32::MAX.into()], 100).is_err());
    for bad in [
        "i32 %a)",
        "i1 %cond) [ \"nonnull\"(ptr null) ]",
        "i1 %cond) #x",
    ] {
        assert!(parse(&ASSUME.replace("i1 noundef %cond) #1", bad)).is_err());
    }
}

const HOOKS: &str = "declare ptr @malloc(i64)
declare ptr @realloc(ptr, i64)
declare ptr @calloc(i64, i64)
declare void @free(ptr)
@alloc = internal constant ptr @malloc
@resize = internal constant ptr @realloc
@zero = internal constant ptr @calloc
@release = internal constant ptr @free
@state = internal global ptr null
define i8 @probe() {
  %a = load ptr, ptr @alloc
  %r = load ptr, ptr @resize
  %z = load ptr, ptr @zero
  %f = load ptr, ptr @release
  %p = call ptr %a(i64 1)
  store i8 31, ptr %p
  %q = call ptr %r(ptr %p, i64 8)
  store ptr %q, ptr @state
  %copy = load ptr, ptr @state
  %x = load i8, ptr %copy
  call void %f(ptr %q)
  %s = call ptr %z(i64 1, i64 1)
  %y = load i8, ptr %s
  call void %f(ptr %s)
  %sum = add i8 %x, %y
  ret i8 %sum
}";

#[test]
fn indirect_hooks_share_checked_guest_heap() {
    let m = parse(HOOKS).unwrap();
    assert_eq!(run(&m, "probe", &[], 512), Ok(31));
    for bad in [
        HOOKS.replace("i64 1)\n  store i8", "i64 -1)\n  store i8"),
        HOOKS.replace("ret i8 %sum", "call void %f(ptr %s)\n  ret i8 %sum"),
    ] {
        assert!(run(&parse(&bad).unwrap(), "probe", &[], 512).is_err());
    }
    assert!(parse(&HOOKS.replace("@malloc(i64)", "@malloc(i32)")).is_err());
    assert!(parse(&HOOKS.replace("ptr null", "ptr @absent")).is_err());
    assert!(parse(&HOOKS.replace("store i8 31", "%h = \x01heap (i64 1)\n  store i8 31")).is_err());
}

#[test]
fn strings_and_comments_do_not_link_heap_wrappers() {
    let m = parse(
        "declare ptr @malloc(i64)
@msg = internal constant [12 x i8] c\"ptr @malloc,\" ; ptr @malloc,
define i32 @probe() {
  ret i32 2
}",
    )
    .unwrap();
    assert_eq!(m.functions.len(), 1);
}

#[test]
fn trap_stops_only_the_selected_guest_path() {
    let ir = "declare void @llvm.trap()
    define i32 @probe(i1 %take) {
        br i1 %take, label %fail, label %ok
    fail:
        call void @llvm.trap() #1
        unreachable
    ok:
        ret i32 9
    }";
    let mut m = parse(ir).unwrap();
    for _ in 0..2 {
        assert_eq!(run(&m, "probe", &[0], 100), Ok(9));
        assert!(run(&m, "probe", &[1], 100).is_err());
        opt::fold(&mut m);
    }
    for bad in [
        "call void @llvm.trap(i1 1)",
        "call i32 @llvm.trap()",
        "call void @llvm.trap() #x",
    ] {
        assert!(parse(&ir.replace("call void @llvm.trap() #1", bad)).is_err());
    }
}
