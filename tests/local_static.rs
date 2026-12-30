#![forbid(unsafe_code)]

use remelt::{interpreter, opt, parser};

// The first byte read on entry makes publication observable on a
// second call. The initializer itself can only store a literal.
const LOCAL: &str = r#"
target datalayout = "e-p:64:64-i64:64"
target triple = "x86_64-pc-linux-gnu"
@_ZZ1fvE1x = linkonce_odr dso_local global i32 0, comdat, align 4
@_ZGVZ1fvE1x = linkonce_odr dso_local global i64 0, comdat, align 8
declare i32 @__cxa_guard_acquire(ptr) local_unnamed_addr #3
declare void @__cxa_guard_release(ptr) local_unnamed_addr #3
declare ptr @llvm.invariant.start.p0(i64 immarg, ptr nocapture) #1

define i32 @f() {
entry:
  %byte = load atomic i8, ptr @_ZGVZ1fvE1x acquire, align 8
  %empty = icmp eq i8 %byte, 0
  br i1 %empty, label %slow, label %done
slow:
  %ok = call i32 @__cxa_guard_acquire(ptr nonnull @_ZGVZ1fvE1x) #4
  %skip = icmp eq i32 %ok, 0
  br i1 %skip, label %done, label %init
init:
  store i32 65533, ptr @_ZZ1fvE1x, align 4
  %token = call ptr @llvm.invariant.start.p0(i64 4, ptr nonnull @_ZZ1fvE1x)
  call void @__cxa_guard_release(ptr nonnull @_ZGVZ1fvE1x) #4
  br label %done
done:
  %value = load i32, ptr @_ZZ1fvE1x, align 4
  %old = zext i8 %byte to i32
  %result = add i32 %value, %old
  ret i32 %result
}
define i32 @twice() {
  %a = call i32 @f()
  %b = call i32 @f()
  %answer = add i32 %a, %b
  ret i32 %answer
}
"#;

#[test]
fn publish_once_per_guest() {
    for literal in [0i32, 42, 65533, -1, i32::MIN, i32::MAX] {
        let ir = LOCAL.replace("65533", &literal.to_string());
        let mut module = parser::parse(&ir).unwrap();
        for _ in 0..2 {
            let expected = literal.wrapping_mul(2).wrapping_add(1) as u32;
            assert_eq!(
                interpreter::run(&module, "f", &[], 100),
                Ok(u64::from(literal as u32))
            );
            assert_eq!(
                interpreter::run(&module, "twice", &[], 100),
                Ok(u64::from(expected))
            );
            assert!(interpreter::run(&module, "twice", &[], 5).is_err());
            opt::promote(&mut module);
            opt::fold(&mut module);
        }
    }
}

#[test]
fn reject_reentry_exceptions_escapes_and_bypass_edges() {
    for (from, to) in [
        ("x86_64-pc-linux-gnu", "x86_64-apple-darwin"),
        ("i64 0, comdat", "i64 1, comdat"),
        ("i32 0, comdat", "i32 1, comdat"),
        (" acquire, align", " monotonic, align"),
        ("icmp eq i8", "icmp ne i8"),
        ("icmp eq i32", "icmp ne i32"),
        ("label %done, label %init", "label %init, label %done"),
        ("entry:", "entry:\n br label %init\ntest:"),
        ("entry:", "entry:\n br label %slow\ntest:"),
        ("entry:", "entry:\n br label %done\ntest:"),
        ("init:", "init:\n %again = call i32 @f()"),
        (
            "init:",
            "init:\n invoke void @throw() to label %done unwind label %slow",
        ),
        ("store i32 65533", "store i32 %ok"),
        ("invariant.start.p0(i64 4", "invariant.start.p0(i64 8"),
        (
            "call void @__cxa_guard_release",
            "call void @__cxa_guard_abort",
        ),
        (
            "ret i32 %result",
            "%unused = load i32, ptr %token\nret i32 %result",
        ),
        (
            "ret i32 %result",
            "store i32 2, ptr @_ZZ1fvE1x\nret i32 %result",
        ),
        (
            "ret i32 %result",
            "store i64 0, ptr @_ZGVZ1fvE1x\nret i32 %result",
        ),
        (
            "ret i32 %result",
            "%p = inttoptr i64 1 to ptr\nret i32 %result",
        ),
        ("@_ZZ1fvE1x", "@_ZZ1fvE1y"),
        ("@__cxa_guard_release(ptr)", "@__cxa_guard_release(i32)"),
    ] {
        let ir = LOCAL.replace(from, to);
        assert_ne!(ir, LOCAL);
        assert!(parser::parse(&ir).is_err(), "{to}");
    }
}

#[test]
fn join_can_supply_values_to_later_phi_nodes() {
    let ir = LOCAL.replace(
        "ret i32 %result",
        "br label %exit\nexit:\n  %copy = phi i32 [ %result, %done ]\n  ret i32 %copy",
    );
    let module = parser::parse(&ir).unwrap();
    assert_eq!(interpreter::run(&module, "twice", &[], 100), Ok(131067));
}
