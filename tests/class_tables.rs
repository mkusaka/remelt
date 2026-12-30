#![forbid(unsafe_code)]

use remelt::{interpreter, opt, parser};

const CLASS: &str = r#"
target datalayout = "e-p:64:64-i64:64"
target triple = "x86_64-pc-linux-gnu"
@_ZTV1D = linkonce_odr dso_local unnamed_addr constant { [3 x ptr] } { [3 x ptr] [ptr null, ptr @_ZTI1D, ptr @_ZN1D1fEv] }, comdat, align 8
@_ZTVN10__cxxabiv120__si_class_type_infoE = external global [0 x ptr]
@_ZTVN10__cxxabiv117__class_type_infoE = external global [0 x ptr]
@_ZTS1B = linkonce_odr dso_local constant [3 x i8] c"1B\00", comdat, align 1
@_ZTS1D = linkonce_odr dso_local constant [3 x i8] c"1D\00", comdat, align 1
@_ZTI1B = linkonce_odr dso_local constant { ptr, ptr } { ptr getelementptr inbounds (ptr, ptr @_ZTVN10__cxxabiv117__class_type_infoE, i64 2), ptr @_ZTS1B }, comdat, align 8
@_ZTI1D = linkonce_odr dso_local constant { ptr, ptr, ptr } { ptr getelementptr inbounds (ptr, ptr @_ZTVN10__cxxabiv120__si_class_type_infoE, i64 2), ptr @_ZTS1D, ptr @_ZTI1B }, comdat, align 8
define i32 @_ZN1D1fEv(ptr %self) {
  ret i32 91
}
define i32 @call(i64 %slot) {
  %obj = alloca ptr, align 8
  store ptr getelementptr inbounds inrange(-16, 8) (i8, ptr @_ZTV1D, i64 16), ptr %obj, align 8
  %vptr = load ptr, ptr %obj
  %address = getelementptr ptr, ptr %vptr, i64 %slot
  %method = load ptr, ptr %address
  %result = call i32 %method(ptr %obj)
  ret i32 %result
}
"#;

#[test]
fn only_dispatch_slots_are_readable() {
    let mut m = parser::parse(CLASS).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut m);
            opt::fold(&mut m);
        }
        let run = |slot| interpreter::run(&m, "call", &[slot], 1000);
        assert_eq!(run(0), Ok(91));
        assert!(run(1).is_err());
        for slot in [u64::MAX, u64::MAX - 1] {
            assert!(run(slot).unwrap_err().contains("out of bounds"));
        }
    }
}

#[test]
fn reject_observed_or_inconsistent_type_information() {
    for (from, to) in [
        ("ptr @_ZTI1B }", "ptr @_ZTI1D }"),
        ("ptr @_ZTI1B }", "ptr @_ZTI1X }"),
        ("ptr @_ZTI1D,", "ptr @_ZTI1B,"),
        ("ptr @_ZN1D1fEv]", "ptr @_ZN1D1gEv]"),
        ("ptr null,", "ptr @_ZTI1B,"),
        ("inrange(-16, 8)", "inrange(-16, 16)"),
        ("i64 16),", "i64 8),"),
        ("i64 2),", "i64 1),"),
        ("c\"1D", "c\"1Q"),
        ("x86_64-pc-linux-gnu", "x86_64-apple-darwin"),
        (
            "%vptr = load ptr, ptr %obj",
            "%vptr = load ptr, ptr @_ZTI1D",
        ),
        (
            "%vptr = load ptr, ptr %obj",
            "%vptr = load ptr, ptr @_ZTV1D",
        ),
        ("ret i32 91", "%n = ptrtoint ptr %self to i64\nret i32 91"),
        ("ret i32 91", "%n = ptrtoaddr ptr %self to i64\nret i32 91"),
    ] {
        let ir = CLASS.replace(from, to);
        assert_ne!(ir, CLASS);
        assert!(parser::parse(&ir).is_err(), "{to}");
    }
}

#[test]
fn symbol_text_alone_does_not_enable_class_lowering() {
    let text = "@_ZTVN10__cxxabiv120__si_class_type_infoE = external global [0 x ptr]";
    let ir = format!(
        "; {text}\n@msg = private constant [{} x i8] c\"{text}\"\ndefine i32 @f() {{\nret i32 1\n}}",
        text.len()
    );
    assert!(parser::parse(&ir).is_ok());
}

#[test]
fn rooted_class_chains_reject_missing_parents_and_cycles() {
    let mut chain = CLASS.to_owned();
    let mut previous = "1B".to_owned();
    let declaration = CLASS.lines().find(|s| s.starts_with("@_ZTI1D =")).unwrap();
    for name in ["1E", "1F", "1G", "1H"] {
        let node = declaration.replace("1D", name).replace("1B", &previous);
        let text = format!(
            r#"@_ZTS{name} = linkonce_odr dso_local constant [3 x i8] c"{name}\00", comdat, align 1"#
        );
        chain = format!("{text}\n{node}\n{chain}");
        previous = name.to_owned();
    }
    chain = chain.replace(declaration, &declaration.replace("1B", &previous));
    assert_eq!(
        interpreter::run(&parser::parse(&chain).unwrap(), "call", &[0], 1000),
        Ok(91)
    );
    for bad in ["1D", "1G", "1M"] {
        let malformed = chain.replace("ptr @_ZTI1B }", &format!("ptr @_ZTI{bad} }}"));
        assert_ne!(chain, malformed);
        assert!(parser::parse(&malformed).is_err());
    }
    let root = CLASS
        .lines()
        .filter(|line| !line.contains("1B") && !line.contains("si_class_type_info"))
        .collect::<Vec<_>>()
        .join("\n");
    let root_desc = CLASS
        .lines()
        .find(|s| s.starts_with("@_ZTI1B ="))
        .unwrap()
        .replace("1B", "1D");
    let root = format!("{root_desc}\n{root}\n");
    assert_eq!(
        interpreter::run(&parser::parse(&root).unwrap(), "call", &[0], 1000),
        Ok(91)
    );
}
