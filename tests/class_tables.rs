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

#[test]
fn typeid_reads_checked_name_and_parent_but_not_abi_tables() {
    let ir = CLASS.split_once("  %address =").unwrap().0.to_string()
        + r#"
  %cell = getelementptr inbounds i8, ptr %vptr, i64 -8
  %info = load ptr, ptr %cell
  %namep = getelementptr inbounds i8, ptr %info, i64 8
  %name = load ptr, ptr %namep
  %basep = getelementptr inbounds i8, ptr %info, i64 16
  %base = load ptr, ptr %basep
  %abi = load ptr, ptr %info
  %other = load ptr, ptr %base
  %a = icmp eq ptr %info, @_ZTI1D
  %b = icmp eq ptr %name, @_ZTS1D
  %c = icmp eq ptr %base, @_ZTI1B
  %d = icmp ne ptr %abi, %other
  %e = and i1 %a, %b
  %f = and i1 %c, %d
  %g = and i1 %e, %f
  %ret = zext i1 %g to i32
  ret i32 %ret
}
"#;
    let run = |input: &str| {
        let mut m = parser::parse(input).unwrap();
        let result = interpreter::run(&m, "call", &[0], 1000);
        opt::promote(&mut m);
        opt::narrow_unsigned(&mut m);
        opt::fold(&mut m);
        assert_eq!(interpreter::run(&m, "call", &[0], 1000), result);
        result
    };
    assert_eq!(run(&ir), Ok(1));
    assert_eq!(
        run(&ir.replace("eq ptr %info, @_ZTI1D", "eq ptr %info, @_ZTI1B")),
        Ok(0)
    );
    assert_eq!(
        run(&ir.replace("eq ptr %name, @_ZTS1D", "eq ptr %name, @_ZTS1B")),
        Ok(0)
    );
    for operation in [
        "%byte = load i8, ptr %abi",
        "%byte = load i8, ptr %other",
        "store i8 0, ptr %name",
        "store ptr null, ptr %cell",
        "store ptr null, ptr %info",
    ] {
        let modified = ir.replace("ret i32 %ret", &format!("{operation}\n  ret i32 %ret"));
        assert!(run(&modified).is_err(), "{operation}");
    }
    for operation in [
        "%x = load ptr, ptr @_ZTI1D",
        "%x = icmp eq ptr %info, @_ZTI9Undefined",
        "%x = icmp eq ptr %abi, @_ZTVN10__cxxabiv117__class_type_infoE",
        "%x = ptrtoint ptr %abi to i64",
    ] {
        let modified = ir.replace("ret i32 %ret", &format!("{operation}\n  ret i32 %ret"));
        assert!(parser::parse(&modified).is_err(), "{operation}");
    }
}

#[test]
fn dynamic_typeid_requires_matching_pointer_paths() {
    let obj = CLASS.split_once("  %address =").unwrap().0;
    let setup = r#"
  %a = getelementptr inbounds i8, ptr %vptr, i64 -8
  %ta = load ptr, ptr %a, align 8
  %other = load ptr, ptr %obj
  %b = getelementptr inbounds i8, ptr %other, i64 -8
  %tb = load ptr, ptr %b, align 8
"#;
    let names = r#"
  %pa = getelementptr inbounds i8, ptr %ta, i64 8
  %na = load ptr, ptr %pa
  %pb = getelementptr inbounds i8, ptr %tb, i64 8
  %nb = load ptr, ptr %pb
"#;
    let run = |setup: &str, fields: &str, op: &str, a: &str, b: &str| {
        let ir = format!(
            "{obj}{setup}{fields}  %equal = icmp {op} ptr %{a}, %{b}\n  %result = zext i1 %equal to i32\n  ret i32 %result\n}}"
        );
        let mut m = parser::parse(&ir).unwrap();
        let result = interpreter::run(&m, "call", &[0], 1000);
        opt::promote(&mut m);
        opt::fold(&mut m);
        assert_eq!(interpreter::run(&m, "call", &[0], 1000), result);
        result
    };
    let compare = |fields, op, a, b| run(setup, fields, op, a, b);
    let typed = setup
        .replace("inbounds i8,", "inbounds ptr,")
        .replace("i64 -8", "i64 -1");
    assert_eq!(run(&typed, "", "eq", "ta", "tb"), Ok(1));
    let wrong = typed.replace("i64 -1", "i64 -2");
    assert!(
        run(&wrong, "", "eq", "ta", "tb")
            .unwrap_err()
            .contains("out of bounds")
    );
    assert_eq!(compare("", "eq", "ta", "tb"), Ok(1));
    assert_eq!(compare(names, "ne", "na", "nb"), Ok(0));
    // Comparing vptrs or mixing name and descriptor addresses cannot
    // enable an otherwise inaccessible negative table slot.
    for (a, b) in [("vptr", "other"), ("ta", "nb"), ("na", "tb")] {
        assert!(
            compare(names, "eq", a, b)
                .unwrap_err()
                .contains("out of bounds")
        );
    }
}

#[test]
fn downcast_requires_a_verified_base_and_zero_adjustment() {
    let mut ir = CLASS.split_once("  %address =").unwrap().0.to_string();
    ir.push_str(
        r#"
  %null = icmp eq i64 %slot, 0
  %object = select i1 %null, ptr null, ptr %obj
  %p = call ptr @__dynamic_cast(ptr %object, ptr @_ZTI1B, ptr @_ZTI1D, i64 0)
  %ok = icmp eq ptr %p, %obj
  %result = zext i1 %ok to i32
  ret i32 %result
}
declare ptr @__dynamic_cast(ptr, ptr, ptr, i64)
"#,
    );
    for line in CLASS
        .lines()
        .filter(|s| s.starts_with("@_ZTS1D =") || s.starts_with("@_ZTI1D ="))
    {
        ir.push_str(&line.replace("1D", "1E"));
        ir.push('\n');
    }
    let sibling = ir.replace("ptr @_ZTI1D, i64 0)", "ptr @_ZTI1E, i64 0)");
    // From D the same target E is a sibling, not a downcast.
    let peer = sibling.replace(
        "ptr @_ZTI1B, ptr @_ZTI1E, i64 0)",
        "ptr @_ZTI1D, ptr @_ZTI1E, i64 -2)",
    );
    assert_ne!(peer, sibling);
    for (input, expected) in [(&ir, 1), (&sibling, 0), (&peer, 0)] {
        let mut m = parser::parse(input).unwrap();
        for _ in 0..2 {
            assert_eq!(interpreter::run(&m, "call", &[1], 1000), Ok(expected));
            assert_eq!(interpreter::run(&m, "call", &[0], 1000), Ok(0));
            assert!(interpreter::run(&m, "call", &[1], 5).is_err());
            opt::promote(&mut m);
            opt::fold(&mut m);
        }
    }
    for (from, to) in [
        ("ptr @_ZTI1D, i64 0)", "ptr @_ZTI1D, i64 -2)"),
        ("ptr @_ZTI1D, i64 0)", "ptr @_ZTI1D, i64 %slot)"),
        ("ptr @_ZTI1D, i64 0)", "ptr %object, i64 0)"),
        ("ptr @_ZTI1B, ptr @_ZTI1D", "ptr @_ZTI1E, ptr @_ZTI1D"),
        ("ptr @_ZTI1B, ptr @_ZTI1D", "ptr @_ZTI1B, ptr @_ZTI1B"),
        ("declare ptr @__dynamic_cast(ptr, ptr, ptr, i64)", ""),
        ("declare ptr @__dynamic_cast", "declare i64 @__dynamic_cast"),
        (
            "ret i32 %result",
            "%escape = ptrtoint ptr %p to i64\n  ret i32 %result",
        ),
    ] {
        let bad = ir.replace(from, to);
        assert_ne!(bad, ir);
        assert!(parser::parse(&bad).is_err(), "{to}");
    }
}

#[test]
fn offset_to_top_must_adjust_the_original_pointer() {
    let mut ir = CLASS.split_once("  %address =").unwrap().0.to_owned();
    ir.push_str(
        r#"  %other = alloca ptr, align 8
  %at = getelementptr inbounds i8, ptr %vptr, i64 -16
  %offset = load i64, ptr %at, align 8
  %top = getelementptr inbounds i8, ptr %obj, i64 %offset
  %same = icmp eq ptr %top, %obj
  %result = zext i1 %same to i32
  ret i32 %result
}
"#,
    );
    let mut m = parser::parse(&ir).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut m);
            opt::fold(&mut m);
        }
        assert_eq!(interpreter::run(&m, "call", &[0], 1000), Ok(1));
    }
    let typed = ir.replace("i8, ptr %vptr, i64 -16", "i64, ptr %vptr, i64 -2");
    assert_ne!(typed, ir);
    let m = parser::parse(&typed).unwrap();
    assert_eq!(interpreter::run(&m, "call", &[0], 1000), Ok(1));
    for (from, to) in [
        ("%obj, i64 %offset", "%other, i64 %offset"),
        ("i8, ptr %vptr, i64 -16", "i64, ptr %vptr, i64 -1"),
        ("i64 %offset", "i64 0"),
        ("i64 -16", "i64 -8"),
    ] {
        let bad = ir.replace(from, to);
        assert_ne!(ir, bad);
        let m = parser::parse(&bad).unwrap();
        let error = interpreter::run(&m, "call", &[0], 1000).unwrap_err();
        assert!(error.contains("out of bounds"), "{error}");
    }
}

#[test]
fn unrelated_hint_rejects_missing_or_related_classes() {
    let (prefix, _) = CLASS.split_once("  %address =").unwrap();
    let root = CLASS.lines().find(|s| s.starts_with("@_ZTI1B =")).unwrap();
    let mut ir = prefix
        .lines()
        .filter(|s| !s.contains("si_class_type_info"))
        .collect::<Vec<_>>()
        .join("\n");
    ir.push_str(
        r#"
  %p = call ptr @__dynamic_cast(ptr %obj, ptr @_ZTI1D, ptr @_ZTI1B, i64 -2)
  %ok = icmp eq ptr %p, null
  %result = zext i1 %ok to i32
  ret i32 %result
}
declare ptr @__dynamic_cast(ptr, ptr, ptr, i64)
"#,
    );
    ir = format!("{}\n{ir}", root.replace("1B", "1D"));
    let mut m = parser::parse(&ir).unwrap();
    for _ in 0..2 {
        assert_eq!(interpreter::run(&m, "call", &[0], 1000), Ok(1));
        opt::promote(&mut m);
        opt::fold(&mut m);
    }
    for (from, to) in [
        ("i64 -2", "i64 0"),
        ("i64 -2", "i64 -1"),
        ("i64 -2", "i64 -3"),
        ("ptr @_ZTI1B, i64", "ptr @_ZTI1D, i64"),
        ("ptr @_ZTI1B, i64", "ptr @_ZTI1X, i64"),
        ("ptr %obj, ptr @_ZTI1D", "ptr %obj, ptr @_ZTI1X"),
    ] {
        let bad = ir.replace(from, to);
        assert_ne!(bad, ir);
        assert!(parser::parse(&bad).is_err(), "{to}");
    }
    // In CLASS, B is an ancestor of D. This is not an unrelated cast.
    let bad = format!("{prefix}  %p ={}", ir.split_once("  %p =").unwrap().1);
    assert!(parser::parse(&bad).is_err());
}

#[test]
fn constructor_tables_require_exact_indices_and_pure_slots_trap() {
    let typed = CLASS.replace(
        "(i8, ptr @_ZTV1D, i64 16)",
        "({ [3 x ptr] }, ptr @_ZTV1D, i32 0, i32 0, i32 2)",
    );
    let run = |s| interpreter::run(&parser::parse(s).unwrap(), "call", &[0], 1000);
    assert_eq!(run(&typed), Ok(91));
    for (from, to) in [
        ("i32 0, i32 0, i32 2", "i32 0, i32 0, i32 1"),
        ("i32 0, i32 0, i32 2", "i32 0, i32 1, i32 2"),
        ("({ [3 x ptr]", "({ [4 x ptr]"),
        ("inrange(-16, 8)", "inrange(-16, 16)"),
    ] {
        let bad = typed.replace(from, to);
        assert_ne!(bad, typed);
        assert!(parser::parse(&bad).is_err(), "{to}");
    }
    let decl = "declare void @__cxa_pure_virtual() unnamed_addr\n";
    let pure = typed.replace("ptr @_ZN1D1fEv]", "ptr @__cxa_pure_virtual]");
    assert!(parser::parse(&pure).is_err());
    assert!(parser::parse(&format!("{typed}{decl}")).is_err());
    let pure = format!("{pure}{decl}");
    assert!(run(&pure).is_err());
    let exact = pure
        .replace(
            "  %result = call i32 %method(ptr %obj)",
            "  call void %method()",
        )
        .replace("ret i32 %result", "ret i32 0");
    assert!(run(&exact).unwrap_err().contains("unreachable"));
    for bad in [
        format!("{pure}{decl}"),
        pure.replace("declare void", "declare i32"),
        pure.replace("ret i32 91", "call void @__cxa_pure_virtual()\nret i32 91"),
    ] {
        assert!(parser::parse(&bad).is_err());
    }
}
