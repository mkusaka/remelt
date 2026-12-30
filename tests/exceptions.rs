#![forbid(unsafe_code)]

use remelt::{codegen, interpreter, opt, parser};

fn fixture() -> String {
    include_str!("throws.ll").replace(
        "; INSERT_BODY",
        "invoke void @throw_int() to label %ok unwind label %clean
ok:
  ret void
clean:
  %ex = landingpad { ptr, i32 } cleanup
  store i8 5, ptr @seen
  resume { ptr, i32 } %ex",
    )
}

#[test]
fn only_exceptions_reach_the_handler() {
    let ir = fixture();
    let module = parser::parse(&ir).unwrap();
    for name in ["throw_int", "relay"] {
        assert_eq!(
            interpreter::run(&module, name, &[], 500),
            Err("uncaught exception".into())
        );
    }
    let mut found = false;
    for fuel in 0..500 {
        match interpreter::run(&module, "probe_resume", &[], fuel) {
            Err(err) => assert_eq!(err, "out of fuel"),
            Ok(value) => {
                assert_eq!(value, 42);
                found = true;
                break;
            }
        }
    }
    assert!(found);
    let trapped = ir.replace(
        "  store i32 37, ptr %object",
        "  %trap = udiv i32 1, 0\n  store i32 37, ptr %object",
    );
    let module = parser::parse(&trapped).unwrap();
    assert_eq!(
        interpreter::run(&module, "probe_resume", &[], 500),
        Err("division by zero".into())
    );
}

#[test]
fn invalid_handlers_are_rejected() {
    let ir = fixture();
    for (from, to) in [
        ("catch ptr null", "catch ptr @_ZTId"),
        ("@_ZTIi = external constant ptr", ""),
        ("@_ZTIi", "@_ZTIe"),
        ("@_ZTIi", "@_ZTIx"),
        (
            "@_ZTIi = external constant ptr",
            "@_ZTIi = external constant ptr\n@_ZTIi = external constant ptr",
        ),
        ("catch ptr null", "filter [0 x ptr] zeroinitializer"),
        ("ptr @_ZTIi, ptr null", "ptr @_ZTIi, ptr @relay"),
        ("ptr @_ZTIi, ptr null", "ptr @_ZTIl, ptr null"),
        ("to label %ok", "to label %clean"),
        ("unwind label %clean", "unwind label %ok"),
        ("ret void", "br label %clean"),
        ("resume { ptr, i32 } %ex", "resume { ptr, i32 } %other"),
        (
            "@__cxa_allocate_exception(i64 4)",
            "@__cxa_allocate_exception(i64 8)",
        ),
        (
            "call void @__cxa_end_catch()",
            "call void @__cxa_begin_catch()",
        ),
    ] {
        let bad = ir.replace(from, to);
        assert_ne!(bad, ir);
        assert!(parser::parse(&bad).is_err(), "{to}");
    }
    let bad_use = ir
        .replace("define void @throw_int()", "define i8 @throw_int()")
        .replace(
            "invoke void @throw_int()",
            "%result = invoke i8 @throw_int()",
        )
        .replace("store i8 5, ptr @seen", "store i8 %result, ptr @seen");
    assert!(parser::parse(&bad_use).unwrap_err().contains("dominate"));
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn unchanged_cpp_unwinds_through_a_cleanup() {
    compare_cpp("itanium")
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn clang_msvc_funclets_match_native_cpp() {
    compare_cpp("msvc")
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn clang_cl_repeated_and_shared_handlers() {
    compare_cpp("cl")
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn compare_cpp(driver: &str) {
    let msvc = driver != "itanium";
    use std::{env, fs, path::PathBuf, process::Command};
    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let path = env::temp_dir().join(format!("remelt-throws-{driver}-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let dir = Temp(path);
    let run = |name: &str, args: &[&str]| {
        let out = Command::new(name)
            .args(args)
            .current_dir(&dir.0)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    fs::write(
        dir.0.join("throw.cc"),
        r#"
extern "C" __attribute__((noinline)) int leaf(int x) {
    if (x < 0) throw x;
    return x + 2;
}
extern "C" __attribute__((noinline)) int bridge(int x) {
    return leaf(x) + 3;
}
extern "C" __attribute__((noinline)) int guarded_bridge(int x,int *p) {
    try { return bridge(x); }
    catch (int &value) { *p += value + 7; value += 3; throw; }
}
extern "C" __attribute__((noinline)) int replace_error(int x,int *p) {
    try { return guarded_bridge(x,p); }
    catch (int value) { throw value + 2; }
}
struct Cleanup {
    int *a;
    ~Cleanup() { *a += 11; }
};
extern "C" __attribute__((noinline)) int middle(int x, int *a) {
    Cleanup c{a};
    return replace_error(x, a) + 1;
}
extern "C" int local(int x) {
    try { if (x < 0) throw x; return x + 8; }
    catch (int v) { return v + 4; }
}
extern "C" int entry(int x) {
    int a = 5;
    try { return middle(x, &a); } catch (int v) { return a + v; }
}
extern "C" int any(int x) {
    int a = 5;
    try { return middle(x, &a); } catch (...) { return a + 10; }
}
extern "C" __attribute__((noinline)) int checked(int x) {
    if ((x & 3) == 1) throw x * 2;
    if ((x & 3) == 2) throw -x;
    return x + 3;
}
extern "C" int sum(int start) {
    int n = 0;
    for (int i=0; i<8; ++i) {
        try { n += checked(start + i); }
        catch (int v) { n -= v; }
    }
    return n;
}
extern "C" __attribute__((noinline)) int via(int (*func)(int), int x) {
    try { return func(x) + 4; }
    catch (int value) { return value * 3; }
}
extern "C" int callback(int x) {
    return via((x & 1) ? checked : leaf,x);
}
extern "C" int by_ref(int x) {
    try { return checked(x); }
    catch (int &value) { ++value; return value + 2; }
}
extern "C" int unnamed(int x) {
    try { return checked(x); }
    catch (const int&) { return 73; }
}
extern "C" int once(int a) {
    try { return checked(a) + checked(a + 3); }
    catch (...) { return 20; }
}
"#,
    )
    .unwrap();
    fs::write(
        dir.0.join("driver.cc"),
        r#"
#include <stdio.h>
extern "C" int entry(int);
extern "C" int local(int);
extern "C" int any(int);
extern "C" int sum(int);
extern "C" int once(int);
extern "C" int by_ref(int);
extern "C" int unnamed(int);
extern "C" int callback(int);
int main() {
    for (int x=-128;x<128;x++) printf("%d %d %d %d %d %d %d %d\n",entry(x),any(x),local(x),sum(x),once(x),by_ref(x),unnamed(x),callback(x));
}
"#,
    )
    .unwrap();
    let levels: &[&str] = match driver {
        "cl" => &["/Od", "/O1", "/O2", "/Ox"],
        _ => &["-O0", "-O1", "-O2", "-O3", "-Os", "-Oz"],
    };
    for &level in levels {
        let mut compile = vec![level, "-S", "-emit-llvm", "throw.cc", "-o", "throw.ll"];
        let input = if msvc {
            compile.push("--target=x86_64-pc-windows-msvc");
            "throw.cc"
        } else {
            "throw.ll"
        };
        if driver == "cl" {
            // /EHs permits extern C functions to propagate exceptions.
            run(
                "clang",
                &[
                    "--driver-mode=cl",
                    "/EHs",
                    level,
                    "/clang:-S",
                    "/clang:-emit-llvm",
                    "/clang:-o",
                    "/clang:throw.ll",
                    "throw.cc",
                ],
            );
        } else {
            run("clang++", &compile);
        }
        run(
            "clang++",
            &[input, "driver.cc", "-fuse-ld=mold", "-o", "native"],
        );
        let native = run("./native", &[]);
        let ir = fs::read_to_string(dir.0.join("throw.ll")).unwrap();
        if msvc {
            assert!(ir.contains("@_CxxThrowException(ptr null, ptr null)"));
            assert!(ir.contains(r#"ptr @"??_R0H@8", i32 8, ptr null]"#));
            if matches!(level, "-O0" | "/Od") {
                let bundle = " [ \"funclet\"(token ";
                assert!(ir.contains(bundle));
                for bad in [
                    ir.replace(bundle, " [ \"funclet\"(token %other"),
                    ir.replace("nounwind", "noreturn"),
                    ir.replace("@@QEAA@XZ", "@@QEAA@XX"),
                    ir.replace(bundle, " [ \"other\"(token "),
                ] {
                    assert_ne!(bad, ir);
                    assert!(parser::parse(&bad).is_err());
                }
            }
            for op in [
                "catchpad",
                "catchret",
                "catchswitch",
                "cleanuppad",
                "cleanupret",
            ] {
                assert!(ir.contains(op), "missing {op} at {level}");
            }
        } else {
            assert!(ir.contains("@__cxa_rethrow("));
            assert!(ir.contains("landingpad") && ir.contains("resume "));
        }
        let mut module = parser::parse(&ir).unwrap_or_else(|e| panic!("{level}: {e}"));
        assert!(ir.lines().any(|line| {
            line.contains("invoke ")
                && line
                    .split('(')
                    .next()
                    .is_some_and(|head| head.contains("i32 %"))
        }));
        assert_eq!(
            interpreter::run(&module, "via", &[0, 5], 2000),
            Err("invalid indirect target".into())
        );
        for optimized in [false, true] {
            if optimized {
                opt::promote(&mut module);
                opt::narrow_unsigned(&mut module);
                opt::fold(&mut module);
            }
            let mut expected = String::new();
            for x in -128i32..128 {
                let call =
                    |name| interpreter::run(&module, name, &[x as u64], 2000).unwrap() as i32;
                use std::fmt::Write;
                writeln!(
                    expected,
                    "{} {} {} {} {} {} {} {}",
                    call("entry"),
                    call("any"),
                    call("local"),
                    call("sum"),
                    call("once"),
                    call("by_ref"),
                    call("unnamed"),
                    call("callback")
                )
                .unwrap();
            }
            assert_eq!(native, expected.as_bytes(), "{level} interpreter");
            let mut code = codegen::generate(&module).unwrap();
            code.push_str(
                r#"
fn main() {
    let mut persistent=Instance::new();
    for x in -128i32..128 {
        let mut call=|name| {
            let result=persistent.run(name,&[x as u64],2000).unwrap() as i32;
            let Instance(Session(Some(machine)))=&persistent else { panic!("closed after {name}") };
            assert!(machine.heap.is_empty() && machine.exception.is_none());
            result
        };
        println!("{} {} {} {} {} {} {} {}",call("entry"),call("any"),call("local"),call("sum"),call("once"),call("by_ref"),call("unnamed"),call("callback"));
    }
    assert_eq!(run("via",&[0,5],2000),Err("invalid indirect target".into()));
    assert_eq!(run("leaf",&[u64::MAX],2000),Err("uncaught exception".into()));
    assert_eq!(run("entry",&[u64::MAX],1),Err("out of fuel".into()));
}
"#,
            );
            fs::write(dir.0.join("translated.rs"), code).unwrap();
            run(
                "rustc",
                &[
                    "--edition=2024",
                    "-Dwarnings",
                    "-C",
                    "link-arg=-fuse-ld=mold",
                    "translated.rs",
                    "-o",
                    "translated",
                ],
            );
            assert_eq!(run("./translated", &[]), native, "{level} generated");
        }
    }
}

#[test]
fn rethrow_retains_the_object_until_the_next_handler() {
    let ir = fixture()
        .replace(
            "declare void @__cxa_end_catch()",
            "declare void @__cxa_end_catch()\ndeclare void @__cxa_rethrow()",
        )
        .replace(
            "  %ex = landingpad { ptr, i32 } cleanup",
            r#"  %inner = landingpad { ptr, i32 } catch ptr null
  %original = extractvalue { ptr, i32 } %inner, 0
  %addr = call ptr @__cxa_begin_catch(ptr %original)
  store i32 41, ptr %addr
  invoke void @__cxa_rethrow() to label %unexpected unwind label %release
release:
  %ex = landingpad { ptr, i32 } cleanup
  call void @__cxa_end_catch()"#,
        )
        .replace(
            "  resume { ptr, i32 } %ex",
            "  resume { ptr, i32 } %ex\nunexpected:\n  unreachable",
        );
    let m = parser::parse(&ir).unwrap();
    assert_eq!(interpreter::run(&m, "probe_resume", &[], 500), Ok(46));
    let shared = ir.replace(
        "  call void @__cxa_end_catch()\n  store i8 5",
        "  br label %shared\nshared:\n  call void @__cxa_end_catch()\n  store i8 5",
    );
    assert_eq!(
        interpreter::run(&parser::parse(&shared).unwrap(), "probe_resume", &[], 500),
        Ok(46)
    );
    let unrelated = shared.replace(
        "unexpected:\n  unreachable",
        "unexpected:\n  br label %shared",
    );
    assert!(parser::parse(&unrelated).is_err());
    // An outer catch-all may replace a cleanup if both arms take
    // ownership, even if one arm is statically unreachable.
    let outer = ir.replace("cleanup", "catch ptr null").replace(
        "  store i8 5, ptr @seen\n  resume { ptr, i32 } %ex",
        r#"  %obj = extractvalue { ptr, i32 } %ex, 0
  br i1 true, label %left, label %right
left:
  %l = call ptr @__cxa_begin_catch(ptr %obj)
  call void @__cxa_end_catch()
  ret void
right:
  %r = call ptr @__cxa_begin_catch(ptr %obj)
  call void @__cxa_end_catch()
  ret void"#,
    );
    assert_eq!(
        interpreter::run(&parser::parse(&outer).unwrap(), "probe_resume", &[], 500),
        Ok(0)
    );
    let missed = outer.replace(
        "  %r = call ptr @__cxa_begin_catch(ptr %obj)\n  call void @__cxa_end_catch()\n",
        "",
    );
    assert!(parser::parse(&missed).is_err());
    let partial = outer.replace("catch ptr null", "catch ptr @_ZTIi");
    assert!(parser::parse(&partial).is_err());
    for (from, to) in [
        (
            "invoke void @__cxa_rethrow()",
            "invoke void @__cxa_rethrow(i32 1)",
        ),
        ("unwind label %release", "unwind label %clean"),
        (
            "  call void @__cxa_end_catch()\n  store i8 5",
            "  store i8 5",
        ),
        (
            "%ex = landingpad { ptr, i32 } cleanup",
            "%ex = landingpad { ptr, i32 } catch ptr null",
        ),
        (
            "%addr = call ptr @__cxa_begin_catch(ptr %original)",
            "%addr = getelementptr i8, ptr %original, i64 0",
        ),
    ] {
        let bad = ir.replace(from, to);
        assert_ne!(bad, ir);
        assert!(parser::parse(&bad).is_err(), "{to}");
    }
}

#[test]
fn rejects_mismatched_exception_slots_and_catch_lifetimes() {
    let ir = fixture().replace(
        "@_ZTIi = external constant ptr",
        "@_ZTIi = external constant ptr\n@_ZTId = external constant ptr",
    );
    let bad = ir.replace(
        "@__cxa_allocate_exception(i64 4)",
        "@__cxa_allocate_exception(i64 8)",
    );
    assert_eq!(
        interpreter::run(&parser::parse(&bad).unwrap(), "probe_resume", &[], 500),
        Err("invalid exception payload".into())
    );
    let repeated = ir.replace("catch ptr null", "catch ptr @_ZTIi\n  catch ptr @_ZTIi");
    let after_default = ir.replace("catch ptr null", "catch ptr null\n  catch ptr @_ZTIi");
    for bad in [repeated, after_default] {
        assert!(parser::parse(&bad).is_err());
    }
    let split = ir.replace(
        "  call void @__cxa_end_catch()",
        "  br label %release\nrelease:\n  call void @__cxa_end_catch()",
    );
    assert_eq!(
        interpreter::run(&parser::parse(&split).unwrap(), "probe_resume", &[], 500),
        Ok(42)
    );
    let unrelated = split.replace("bad:\n  ret i8 0", "bad:\n  br label %release");
    assert!(
        parser::parse(&unrelated)
            .unwrap_err()
            .contains("inconsistent catch lifetime")
    );
}

#[test]
fn missed_catches_only_run_the_cleanup_path() {
    let ir = fixture().replace(
        "@_ZTIi = external constant ptr",
        "@_ZTIi = external constant ptr\n@_ZTId = external constant ptr",
    );
    for (clauses, value) in [
        ("catch ptr @_ZTId", 37),
        ("cleanup\n  catch ptr @_ZTId", 42),
    ] {
        let source = ir.replace("cleanup", clauses);
        let module = parser::parse(&source).unwrap();
        assert_eq!(
            interpreter::run(&module, "probe_resume", &[], 500),
            Ok(value)
        );
    }
}

#[test]
fn invoke_inside_a_catch_closes_both_paths() {
    let source = fixture().replace(
        "  %ex = landingpad { ptr, i32 } cleanup",
        r#"  %inner = landingpad { ptr, i32 } catch ptr null
  %original = extractvalue { ptr, i32 } %inner, 0
  %addr = call ptr @__cxa_begin_catch(ptr %original)
  store i32 41, ptr %addr
  invoke void @throw_int() to label %done unwind label %release
done:
  call void @__cxa_end_catch()
  ret void
release:
  %ex = landingpad { ptr, i32 } cleanup
  call void @__cxa_end_catch()"#,
    );
    let module = parser::parse(&source).unwrap();
    // The new exception contains 37. Closing the first catch must
    // release its updated object (41), leaving the second one live.
    assert_eq!(interpreter::run(&module, "probe_resume", &[], 500), Ok(42));
    for (from, to) in [
        ("done:\n  call void @__cxa_end_catch()", "done:"),
        ("cleanup\n  call void @__cxa_end_catch()", "cleanup"),
        ("cleanup", "catch ptr null"),
        ("ok:\n  ret void", "ok:\n  br label %done"),
    ] {
        let bad = source.replace(from, to);
        assert_ne!(source, bad);
        assert!(parser::parse(&bad).is_err(), "{to}");
    }
}

#[test]
fn shared_end_catch_releases_exactly_once_after_phis() {
    let ir = fixture().replace(
        "  call void @__cxa_end_catch()",
        r#"  %first = icmp eq i32 %i, 37
  br i1 %first, label %left, label %right
left:
  br label %release
right:
  br label %release
release:
  %flag = phi i8 [1, %left], [2, %right]
  call void @__cxa_end_catch()
  store i8 %flag, ptr @seen"#,
    );
    for (word, result) in [(37, 38), (38, 40)] {
        let source = ir.replace("store i32 37,", &format!("store i32 {word},"));
        // Negative guest-only probe. Reading through the former catch
        // pointer must trap immediately after the shared release.
        let stale = source.replace("%x = load i8, ptr @seen", "%x = load i8, ptr %ptr");
        for (source, expected) in [
            (source, Ok(result)),
            (stale, Err("invalid allocation".into())),
        ] {
            let mut module = parser::parse(&source).unwrap();
            for pass in 0..2 {
                if pass == 1 {
                    opt::promote(&mut module);
                    opt::narrow_unsigned(&mut module);
                    opt::fold(&mut module);
                }
                assert_eq!(
                    interpreter::run(&module, "probe_resume", &[], 500),
                    expected
                );
            }
        }
    }
}

#[test]
fn trap_elision_rejects_live_edges_and_entry_traps() {
    let ir = fixture().replace(
        "declare void @__cxa_end_catch()",
        "declare void @__cxa_end_catch()\ndeclare void @llvm.trap()",
    );
    let trap = "forward:\n  br label %stop\nstop:\n  call void @llvm.trap()\n  unreachable\n";
    let dead = ir.replace("ok:\n  ret void", &format!("{trap}ok:\n  ret void"));
    assert_eq!(
        interpreter::run(&parser::parse(&dead).unwrap(), "probe_resume", &[], 500),
        Ok(42)
    );
    for target in ["forward", "stop"] {
        let live = dead.replace("to label %ok", &format!("to label %{target}"));
        assert!(parser::parse(&live).is_err());
    }
    let entry = ir.replace(
        "entry:\ninvoke void @throw_int",
        &format!("{trap}entry:\ninvoke void @throw_int"),
    );
    assert_ne!(entry, ir);
    assert!(parser::parse(&entry).is_err());
}

fn reject_itanium_edits(ir: &str, changes: &[(&str, &str)]) {
    for &(from, to) in changes {
        let bad = ir.replacen(from, to, 1);
        assert_ne!(bad, ir, "missing {from}");
        let error = parser::parse(&bad).unwrap_err();
        assert_eq!(error, "unsupported C++ exception layout", "{from} -> {to}");
    }
}

#[test]
fn eh_itanium_catch_all_selector_and_runtime_contracts() {
    // A pointer descriptor in the same module must not adjust an integer
    // payload, even if the handler follows begin_catch with a byte GEP.
    let ir = fixture()
        .replace(
            "@seen = internal",
            "$relay = comdat any\n@_ZTIPKc = external constant ptr\n@seen = internal",
        )
        .replace(
            "%i = load i32, ptr %ptr",
            "%p = getelementptr i8, ptr %ptr, i64 0\n%i = load i32, ptr %p",
        )
        .replace(
            "ret i8 %r\n}",
            r#"%selector = extractvalue { ptr, i32 } %pad, 1
  %expected = call i32 @llvm.eh.typeid.for.p0(ptr null)
  %matches = icmp eq i32 %selector, %expected
  %result = select i1 %matches, i8 %r, i8 0
  ret i8 %result
}
declare i32 @llvm.eh.typeid.for.p0(ptr)"#,
        );
    assert_eq!(
        interpreter::run(&parser::parse(&ir).unwrap(), "probe_resume", &[], 500),
        Ok(42)
    );
    assert!(parser::parse(&ir.replace("comdat any", "comdat exactmatch")).is_err());
    reject_itanium_edits(
        &ir,
        &[
            ("define void @throw_int()", "define void @__cxa_throw()"),
            (
                "@__cxa_allocate_exception(i64 4)",
                "@__cxa_allocate_exception(i64 3)",
            ),
            ("%object = call ptr", "call ptr"),
            (
                "call void @__cxa_throw(",
                "%bogus = call void @__cxa_throw(",
            ),
            ("unreachable", "ret void"),
            (
                "define void @relay() personality ptr @__gxx_personality_v0",
                "define void @relay()",
            ),
            ("%ex = landingpad", "landingpad"),
            (
                "%ptr = call ptr @__cxa_begin_catch",
                "call ptr @__cxa_begin_catch",
            ),
            (
                "%p = getelementptr",
                "%nested = call ptr @__cxa_begin_catch(ptr %obj)\n%p = getelementptr",
            ),
            (
                "call void @__cxa_end_catch()",
                "call void @__cxa_end_catch(ptr %obj)",
            ),
            (
                "call void @__cxa_end_catch()",
                "%bogus = call void @__cxa_end_catch()",
            ),
            (
                "call void @__cxa_end_catch()",
                "call void @__cxa_throw(ptr %obj, ptr @_ZTIi, ptr null)\nunreachable",
            ),
        ],
    );
    for misplaced in [
        "%ex = landingpad { ptr, i32 } cleanup",
        "resume { ptr, i32 } %ex",
        "%p = call ptr @__cxa_begin_catch(ptr %object)",
    ] {
        let bad = ir.replace("store i32 37, ptr %object", misplaced);
        assert_eq!(
            parser::parse(&bad).unwrap_err(),
            "unsupported C++ exception layout"
        );
    }
}

#[test]
fn eh_itanium_landingpad_position_is_checked_before_dispatch() {
    let ir = fixture();
    for (from, to) in [
        (
            "invoke void @throw_int()",
            "%entry_pad = landingpad { ptr, i32 } cleanup\ninvoke void @throw_int()",
        ),
        (
            "%ex = landingpad",
            "%before = add i32 1, 2\n%ex = landingpad",
        ),
        (
            "%ex = landingpad",
            "%prior = landingpad { ptr, i32 } cleanup\n%ex = landingpad",
        ),
    ] {
        let bad = ir.replace(from, to);
        assert!(
            parser::parse(&bad)
                .unwrap_err()
                .contains("misplaced landingpad")
        );
    }
    for dead in [
        "dead:\n  call void @llvm.trap()\n  ret void",
        "dead:\n  br label %invalid name",
    ] {
        let bad = ir.replace("clean:\n", &format!("{dead}\nclean:\n"));
        assert!(parser::parse(&bad).is_err());
    }
}

#[test]
fn eh_itanium_rethrow_checks_cleanup_ownership_across_branches() {
    let ir = include_str!("throws.ll")
        .replace(
            "declare void @__cxa_end_catch()",
            "declare void @__cxa_end_catch()\ndeclare void @__cxa_rethrow()",
        )
        .replace(
            "; INSERT_BODY",
            r#"invoke void @throw_int() to label %exit unwind label %inner
exit:
  ret void
inner:
  %first = landingpad { ptr, i32 } catch ptr null
  %object = extractvalue { ptr, i32 } %first, 0
  %value = call ptr @__cxa_begin_catch(ptr %object)
  br label %again
again:
  store i32 51, ptr %value
  invoke void @__cxa_rethrow() to label %never unwind label %cleanup
never:
  unreachable
cleanup:
  %record = landingpad { ptr, i32 } cleanup
  br label %finish
finish:
  call void @__cxa_end_catch()
  resume { ptr, i32 } %record"#,
        );
    assert_eq!(
        interpreter::run(&parser::parse(&ir).unwrap(), "probe_resume", &[], 500),
        Ok(51)
    );
    // A branch or unwind edge still pending when the function ends
    // cannot transfer catch ownership to another function.
    for (from, to) in [
        ("br label %again", "br label %missing\n}"),
        ("unwind label %cleanup", "unwind label %missing\n}"),
        (
            "br label %again",
            "br i1 true, label %again, label %cleanup",
        ),
        (
            "br label %again",
            "br label %again\nother:\n%alias = getelementptr i8, ptr %object, i64 0\n%q = call ptr @__cxa_begin_catch(ptr %alias)\nbr label %again",
        ),
    ] {
        let bad = ir.replacen(from, to, 1);
        assert_eq!(
            parser::parse(&bad).unwrap_err(),
            "unsupported C++ exception layout"
        );
    }
    let unclaimed = ir
        .replace(
            "} cleanup\n  br label %finish",
            "} catch ptr null\n  br label %finish",
        )
        .replace("resume { ptr, i32 } %record", "br label %unclaimed");
    assert_eq!(
        parser::parse(&unclaimed).unwrap_err(),
        "unsupported C++ exception layout"
    );

    // A real landing pad cannot also serve as a shared tail of another
    // cleanup, regardless of which edge the parser encounters first.
    let split = ir.replace("br label %again", "br i1 true, label %again, label %other");
    let other = "other:\n  invoke void @__cxa_rethrow() to label %never unwind label %finish\n";
    for label in ["cleanup:", "finish:"] {
        let bad = split.replace(label, &format!("{other}{label}"));
        assert_eq!(
            parser::parse(&bad).unwrap_err(),
            "unsupported C++ exception layout"
        );
    }
    reject_itanium_edits(
        &ir,
        &[
            ("br label %again", "br label %bad name"),
            ("br label %again", "br i1 true"),
            (
                "invoke void @__cxa_rethrow()",
                "%bad = invoke void @__cxa_rethrow()",
            ),
            (
                "invoke void @__cxa_rethrow()",
                "%bad = invoke void @__cxa_throw(ptr %object, ptr @_ZTIi, ptr null)",
            ),
            ("unwind label %cleanup", "unwind label %bad name"),
            (
                "%record = landingpad",
                "%before = add i32 1, 2\n%record = landingpad",
            ),
            ("br label %finish", "br label %bad name"),
            (
                "br label %finish",
                "invoke void @throw_int() to label %exit unwind label %inner",
            ),
            (
                "br label %finish",
                "%nested = call ptr @__cxa_begin_catch(ptr %object)",
            ),
        ],
    );
}
