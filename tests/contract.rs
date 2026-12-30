#![forbid(unsafe_code)]
//! Treat the documented opcode table as executable release evidence.
use remelt::{codegen, interpreter, opt, parser};
use std::collections::BTreeSet;

fn accepted(op: &str) -> (&'static str, u64) {
    match op {
        "callbr" => (
            "callbr void asm sideeffect \"jmp ${0:l}\", \"!i\"() to label %skip [label %take]\nskip:\nret i8 1\ntake:\nret i8 23",
            23,
        ),
        "cleanupret" | "cleanuppad" => (
            "invoke void @remelt_throw_int() to label %ok unwind label %clean\nok:\nret void\nclean:\n%e = cleanuppad within none []\nstore i8 5, ptr @seen\ncleanupret from %e unwind to caller",
            42,
        ),
        "catchret" | "catchswitch" | "catchpad" => (
            "invoke void @relay() to label %bad unwind label %dispatch\nbad:\nret i8 0\ndispatch:\n%sw = catchswitch within none [label %caught] unwind to caller\ncaught:\n%pad = catchpad within %sw [ptr @\"??_R0H@8\", i32 0, ptr %dest]\n%value = load i32, ptr %dest\n%small = trunc i32 %value to i8\ncatchret from %pad to label %done\ndone:\n%v = load i8, ptr @seen\n%r = add i8 %v, %small\nret i8 %r",
            42,
        ),
        "landingpad" | "resume" => (
            "invoke void @throw_int() to label %ok unwind label %clean\nok:\nret void\nclean:\n%e = landingpad { ptr, i32 }\ncleanup\nstore i8 5, ptr @seen\nresume { ptr, i32 } %e",
            42,
        ),
        "invoke" => (
            "%invoke = invoke i8 @helper()\nto label %ok unwind label %failed\nok:\nret i8 %invoke\nfailed:\n%e = landingpad { ptr, i32 }\ncleanup\nresume { ptr, i32 } %e",
            11,
        ),
        "fneg" => (
            "%v = fneg float 3.0\n%r = fptosi float %v to i8\nret i8 %r",
            253,
        ),
        "fadd" => (
            "%v = fadd double 1.5, 2.5\n%r = fptoui double %v to i8\nret i8 %r",
            4,
        ),
        "fsub" => (
            "%v = fsub float 3.5, 1.5\n%r = fptoui float %v to i8\nret i8 %r",
            2,
        ),
        "fmul" => (
            "%v = fmul float 3.0, 2.5\n%r = fptoui float %v to i8\nret i8 %r",
            7,
        ),
        "fdiv" => (
            "%v = fdiv double 7.0, 2.0\n%r = fptoui double %v to i8\nret i8 %r",
            3,
        ),
        "frem" => (
            "%v = frem double 7.0, 2.0\n%r = fptoui double %v to i8\nret i8 %r",
            1,
        ),
        "fcmp" => (
            "%v = fcmp uno float 0x7FF8000000000000, 0.0\n%r = zext i1 %v to i8\nret i8 %r",
            1,
        ),
        "fptoui" => ("%r = fptoui float 201.75 to i8\nret i8 %r", 201),
        "fptosi" => ("%r = fptosi double -1.75 to i8\nret i8 %r", 255),
        "uitofp" => (
            "%v = uitofp i8 211 to double\n%r = fptoui double %v to i8\nret i8 %r",
            211,
        ),
        "sitofp" => (
            "%v = sitofp i8 -3 to float\n%r = fptosi float %v to i8\nret i8 %r",
            253,
        ),
        "fptrunc" => (
            "%v = fptrunc double 4.5 to float\n%r = fptoui float %v to i8\nret i8 %r",
            4,
        ),
        "fpext" => (
            "%v = fpext float 2.5 to double\n%r = fptoui double %v to i8\nret i8 %r",
            2,
        ),
        "fence" => ("fence seq_cst\nret i8 7", 7),
        "atomicrmw" => (
            "%p = alloca i8\nstore atomic i8 2, ptr %p release, align 1\n%old = atomicrmw add ptr %p, i8 3 monotonic\n%r = load atomic i8, ptr %p acquire, align 1\nret i8 %r",
            5,
        ),
        "cmpxchg" => (
            "%p = alloca i8\nstore i8 9, ptr %p\n%pair = cmpxchg ptr %p, i8 9, i8 4 seq_cst acquire\n%old = extractvalue {i8,i1} %pair, 0\nret i8 %old",
            9,
        ),
        "extractvalue" => ("%r = extractvalue {i32,i8} {i32 1,i8 5}, 1\nret i8 %r", 5),
        "insertvalue" => (
            "%v = insertvalue {i8,i1} poison, i8 42, 0\n%r = extractvalue {i8,i1} %v, 0\nret i8 %r",
            42,
        ),
        "extractelement" => (
            "%r = extractelement <2 x i8> <i8 5, i8 7>, i32 1\nret i8 %r",
            7,
        ),
        "insertelement" => (
            "%v = insertelement <2 x i8> poison, i8 42, i64 0\n%r = extractelement <2 x i8> %v, i64 0\nret i8 %r",
            42,
        ),
        "shufflevector" => (
            "%v = shufflevector <2 x i8> zeroinitializer, <2 x i8> <i8 1, i8 2>, <2 x i32> <i32 3, i32 0>\n%r = extractelement <2 x i8> %v, i32 0\nret i8 %r",
            2,
        ),
        "ptrtoint" => (
            "%r = ptrtoint ptr null to i64\n%b = trunc i64 %r to i8\nret i8 %b",
            0,
        ),
        "inttoptr" => (
            "%p = inttoptr i64 0 to ptr\n%c = icmp eq ptr %p, null\n%b = zext i1 %c to i8\nret i8 %b",
            1,
        ),
        "bitcast" => (
            "%v = bitcast i32 1065353216 to float\n%r = fptoui float %v to i8\nret i8 %r",
            1,
        ),
        "unreachable" => (
            "br i1 true, label %ok, label %bad\nok:\nret i8 3\nbad:\nunreachable",
            3,
        ),
        "freeze" => ("%x = freeze i8 poison\n%y = xor i8 %x, %x\nret i8 %y", 0),
        "addrspacecast" => (
            "%a = alloca i8\n%p = addrspacecast ptr %a to ptr addrspace(1)\nstore i8 51, ptr addrspace(1) %p\n%v = load i8, ptr %a\nret i8 %v",
            51,
        ),
        "va_arg" => (
            "%r = va_arg ptr %ap, i64\ncall void @llvm.va_end(ptr %ap)\n%v = trunc i64 %r to i8\nret i8 %v",
            42,
        ),
        "ret" => ("ret i8 42", 42),
        "br" => ("br label %exit\nexit:\nret i8 9", 9),
        "indirectbr" => (
            "indirectbr ptr blockaddress(@probe_indirectbr, %b), [label %a, label %b]\na:\nret i8 1\nb:\nret i8 2",
            2,
        ),
        "switch" => (
            "switch i8 3, label %a [ i8 3, label %b ]\na:\nret i8 0\nb:\nret i8 7",
            7,
        ),
        "add" => ("%r = add i8 255, 2\nret i8 %r", 1),
        "sub" => ("%r = sub i8 0, 1\nret i8 %r", 255),
        "mul" => ("%r = mul i8 64, 5\nret i8 %r", 64),
        "udiv" => ("%r = udiv i8 254, 2\nret i8 %r", 127),
        "sdiv" => ("%r = sdiv i8 -7, 2\nret i8 %r", 253),
        "urem" => ("%r = urem i8 255, 7\nret i8 %r", 3),
        "srem" => ("%r = srem i8 -7, 3\nret i8 %r", 255),
        "shl" => ("%r = shl i8 3, 7\nret i8 %r", 128),
        "lshr" => ("%r = lshr i8 128, 7\nret i8 %r", 1),
        "ashr" => ("%r = ashr i8 -128, 7\nret i8 %r", 255),
        "and" => ("%r = and i8 6, 3\nret i8 %r", 2),
        "or" => ("%r = or i8 6, 3\nret i8 %r", 7),
        "xor" => ("%r = xor i8 6, 3\nret i8 %r", 5),
        "alloca" | "load" | "store" | "getelementptr" => (
            "%a = alloca [2 x i8]\n%p = getelementptr [2 x i8], ptr %a, i32 0, i32 1\nstore i8 77, ptr %p\n%r = load i8, ptr %p\nret i8 %r",
            77,
        ),
        "trunc" => ("%r = trunc i32 258 to i8\nret i8 %r", 2),
        "zext" => ("%r = zext i3 7 to i8\nret i8 %r", 7),
        "sext" => ("%r = sext i3 7 to i8\nret i8 %r", 255),
        "icmp" => (
            "%c = icmp slt i8 255, 0\n%r = zext i1 %c to i8\nret i8 %r",
            1,
        ),
        "phi" => (
            "br label %exit\nexit:\n%r = phi i8 [ 19, %entry ]\nret i8 %r",
            19,
        ),
        "call" => ("%r = call i8 @helper()\nret i8 %r", 11),
        "select" => ("%r = select i1 false, i8 4, i8 5\nret i8 %r", 5),
        _ => panic!("no positive example for {op}"),
    }
}

fn invalid_funclet(op: &str) -> &'static str {
    match op {
        "cleanupret" => "cleanupret from %pad unwind to caller",
        "catchret" => "catchret from %pad to label %next",
        "catchswitch" => "%r = catchswitch within none [label %exit] unwind to caller",
        "cleanuppad" => "%r = cleanuppad within none []",
        "catchpad" => "%r = catchpad within %scope []",

        _ => panic!("no rejection example for {op}"),
    }
}

#[test]
fn documented_llvm19_inventory() {
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut supported = 0;
    for row in include_str!("../docs/coverage.md")
        .lines()
        .filter(|l| l.starts_with("| "))
    {
        let mut fields = row.split('|').skip(1).map(str::trim);
        let Ok(id) = fields.next().unwrap().parse::<u32>() else {
            continue;
        };
        let op = fields.next().unwrap().trim_matches('`');
        let status = fields.next().unwrap();
        assert!(
            ids.insert(id) && names.insert(op),
            "duplicate row {id} {op}"
        );
        match status {
            "subset" => {
                supported += 1;
                let (body, value) = accepted(op);
                assert!(body.split_whitespace().any(|s| s == op));
                let symbol = format!("probe_{op}");
                let case = if matches!(op, "landingpad" | "resume") {
                    include_str!("throws.ll").replace("; INSERT_BODY", body)
                } else if op == "invoke" {
                    include_str!("invoke.ll").replace("; INSERT_BODY", body)
                        + "\ndefine i8 @helper() {\nret i8 11\n}"
                } else if op == "va_arg" {
                    include_str!("variadic.ll").replace("; INSERT_BODY", body)
                } else {
                    format!(
                        "define i8 @{symbol}() {{\nentry:\n{body}\n}}\ndefine i8 @helper() {{\nret i8 11\n}}"
                    )
                };
                let ir = if matches!(
                    op,
                    "catchret" | "catchswitch" | "catchpad" | "cleanupret" | "cleanuppad"
                ) {
                    funclet_ir()
                } else {
                    format!(
                        "target datalayout = \"e-p:64:64-i64:64\"\ntarget triple = \"x86_64-pc-linux-gnu\"\n{case}"
                    )
                };
                let mut m = parser::parse(&ir).unwrap_or_else(|e| panic!("{op}: {e}"));
                for optimized in [false, true] {
                    if optimized {
                        opt::promote(&mut m);
                        opt::fold(&mut m);
                    }
                    assert_eq!(interpreter::run(&m, &symbol, &[], 100), Ok(value), "{op}");
                    assert!(codegen::generate(&m).is_ok(), "{op}");
                }
            }
            _ => panic!("unrecognized status {status} for {op}"),
        }
    }
    assert_eq!(ids, (1..=67).filter(|id| !matches!(id, 58 | 59)).collect());
    assert_eq!(supported, 65);
}

#[test]
fn operand_and_target_boundaries() {
    for expr in [
        "add i65 1, 2",
        "fadd fast float 1.0, 1.0",
        "fcmp nnan oeq double 1.0, 1.0",
        "icmp eq float 1.0, 1.0",
        "fpext double 1.0 to float",
        "bitcast float 1.0 to i64",
        "bitcast ptr null to i64",
        "bitcast i64 0 to ptr",
        "ptrtoint ptr null to i32",
        "ptrtoint i64 0 to i64",
        "inttoptr i32 0 to ptr",
        "inttoptr double 1.0 to ptr",
        "fneg i32 1",
        "fneg float 0x3FF0000000000001",
        "fneg half 1.0",
        "add <2 x i8> %x, %y",
        "load volatile i8, ptr null",
        "load atomic i8, ptr null release, align 1",
        "sdiv i8 poison, 1",
        "add nsw i8 undef, 1",
        "call i8 %fp()",
        "call i8 @external()",
        "alloca {i8,[2 x i7]}",
    ] {
        let ir = format!("define void @f() {{\n%r = {expr}\nret void\n}}");
        assert!(
            parser::parse(&ir).unwrap_err().starts_with("line 2:"),
            "{expr}"
        );
    }
    for layout in ["E-p:64:64", "e-p:32:32", "e-p0:32:32"] {
        let ir = format!("target datalayout = \"{layout}\"\ndefine void @f() {{\nret void\n}}");
        assert!(parser::parse(&ir).unwrap_err().contains("layout"));
    }
}

#[test]
fn runtime_traps_survive_folding() {
    for (expr, error) in [
        ("udiv i8 1, 0", "division by zero"),
        ("sdiv i8 -128, -1", "invalid signed division"),
        ("shl i8 1, 8", "poison consumed"),
    ] {
        let ir = format!("define i8 @f() {{\n%r = {expr}\nret i8 %r\n}}");
        let mut m = parser::parse(&ir).unwrap();
        opt::fold(&mut m);
        assert_eq!(interpreter::run(&m, "f", &[], 10).unwrap_err(), error);
    }
}

#[test]
fn floating_storage_preserves_literal_bits() {
    for (ty, bits, literal, expected) in [
        ("float", "i32", "-0.000000e+00", 0x8000_0000),
        ("float", "i32", "0x3FF0000000000000", 0x3f80_0000),
        ("float", "i32", "0x7FF8000020000000", 0x7fc0_0001),
        ("double", "i64", "0xFFF0000000000000", 0xfff0_0000_0000_0000),
    ] {
        let ir = format!(
            "define {bits} @f() {{\n%p = alloca {ty}\nstore {ty} {literal}, ptr %p\n%v = load {ty}, ptr %p\n%r = bitcast {ty} %v to {bits}\nret {bits} %r\n}}"
        );
        let m = parser::parse(&ir).unwrap();
        assert_eq!(interpreter::run(&m, "f", &[], 100), Ok(expected));
    }
}

#[test]
fn floating_predicates_distinguish_unordered_operands() {
    for pred in [
        "false", "oeq", "ogt", "oge", "olt", "ole", "one", "ord", "ueq", "ugt", "uge", "ult",
        "ule", "une", "uno", "true",
    ] {
        let ir =
            format!("define i1 @f(double %x) {{\n%r = fcmp {pred} double %x, 2.0\nret i1 %r\n}}");
        let m = parser::parse(&ir).unwrap();
        let unordered = pred.starts_with('u') || pred == "true";
        let less = matches!(
            pred,
            "olt" | "ole" | "one" | "ord" | "ult" | "ule" | "une" | "true"
        );
        for (input, expected) in [(f64::NAN, unordered), (1.0, less)] {
            assert_eq!(
                interpreter::run(&m, "f", &[input.to_bits()], 100),
                Ok(u64::from(expected)),
                "{pred}"
            );
        }
    }
}

#[test]
fn fused_intrinsics_round_only_once() {
    // (1 + epsilon) * (1 - epsilon) - 1 equals -epsilon^2. Rounding
    // the product separately would lose the entire residual.
    for (ty, suffix, a, b, c, result) in [
        (
            "float",
            "f32",
            0x3f80_0001,
            0x3f7f_fffe,
            0xbf80_0000,
            0xa880_0000,
        ),
        (
            "double",
            "f64",
            0x3ff0_0000_0000_0001,
            0x3fef_ffff_ffff_fffe,
            0xbff0_0000_0000_0000,
            0xb970_0000_0000_0000,
        ),
    ] {
        for intrinsic in ["fma", "fmuladd"] {
            let ir = format!(
                "define {ty} @f({ty} %a, {ty} %b, {ty} %c) {{\n %r = tail call {ty} @llvm.{intrinsic}.{suffix}({ty} %a, {ty} %b, {ty} %c)\n ret {ty} %r\n}}"
            );
            let module = parser::parse(&ir).unwrap();
            assert_eq!(interpreter::run(&module, "f", &[a, b, c], 100), Ok(result));
            assert!(codegen::generate(&module).is_ok());
            assert!(parser::parse(&ir.replace(suffix, "f16")).is_err());
            assert!(parser::parse(&ir.replace(&format!(", {ty} %c)\n"), ")\n")).is_err());
            assert!(parser::parse(&ir.replace("tail call", "tail call fast")).is_err());
        }
    }
}

#[test]
fn guest_pointer_roundtrip_and_ordering() {
    let mut m = parser::parse(
        r#"
define i8 @roundtrip() {
  %p = alloca [4 x i8]
  %alias = bitcast ptr %p to ptr
  %base = ptrtoint ptr %alias to i64
  %addr = add i64 %base, 3
  %q = inttoptr i64 %addr to ptr
  %last = getelementptr i8, ptr %p, i64 3
  %eq = icmp eq ptr %last, %q
  %gt = icmp ugt ptr %q, %p
  %ok = and i1 %eq, %gt
  %v = select i1 %ok, i8 73, i8 0
  store i8 %v, ptr %q
  %x = load i8, ptr %last
  %y = bitcast i8 %x to i8
  ret i8 %y
}
define i1 @cross() {
  %a = alloca i8
  %b = alloca i8
  %c = icmp ult ptr %a, %b
  ret i1 %c
}
define i8 @bad() {
  %p = inttoptr i64 1 to ptr
  %x = load i8, ptr %p
  ret i8 %x
}
"#,
    )
    .unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut m);
            opt::fold(&mut m);
        }
        assert_eq!(interpreter::run(&m, "roundtrip", &[], 100), Ok(73));
        assert!(interpreter::run(&m, "cross", &[], 100).is_err());
        assert!(interpreter::run(&m, "bad", &[], 100).is_err());
        let rust = codegen::generate(&m).unwrap();
        assert!(rust.contains("cmp(\"pult\""));
    }
}

#[test]
fn saturating_unsigned_intrinsics() {
    for (op, a, b, expected) in [
        ("usub", 3, 6, 0),
        ("usub", 6, 3, 3),
        ("uadd", 25, 10, 31),
        ("uadd", 3, 6, 9),
    ] {
        let ir = format!(
            "define i5 @f() {{\n%r = call i5 @llvm.{op}.sat.i5(i5 {a}, i5 {b})\nret i5 %r\n}}"
        );
        let mut m = parser::parse(&ir).unwrap();
        assert_eq!(interpreter::run(&m, "f", &[], 100), Ok(expected));
        opt::fold(&mut m);
        assert_eq!(interpreter::run(&m, "f", &[], 100), Ok(expected));
    }
}

#[test]
fn funclets_require_a_valid_personality_and_scope() {
    for op in [
        "catchpad",
        "catchswitch",
        "catchret",
        "cleanuppad",
        "cleanupret",
    ] {
        let example = invalid_funclet(op);
        let ir = format!("define void @probe() {{\n{example}\n}}");
        assert_eq!(
            parser::parse(&ir).unwrap_err(),
            "line 2: unsupported instruction",
            "{op}"
        );
    }
}

fn funclet_ir() -> String {
    include_str!("funclets.ll")
        .replace("; INSERT_RTTI", include_str!("../src/msvc-int.ll"))
        .replace("; INSERT_CLEANUP", accepted("cleanupret").0)
        .replace("; INSERT_CATCH", accepted("catchret").0)
}

#[test]
fn malformed_funclet_graphs_are_rejected() {
    let ir = funclet_ir();
    for (from, to) in [
        ("windows-msvc", "linux-gnu"),
        ("windows-msvc", "windows-msvc-invalid"),
        (
            "@_CxxThrowException(ptr, ptr)",
            "@_CxxThrowException(i32, ptr)",
        ),
        ("@__CxxFrameHandler3(...)", "@__CxxFrameHandler3(ptr)"),
        (
            "store i8 5, ptr @seen",
            "%leak = extractvalue { ptr, i32 } %e, 0\nstore i8 5, ptr @seen",
        ),
        (
            "catchret from %pad",
            "%leak = extractvalue { ptr, i32 } %sw, 0\ncatchret from %pad",
        ),
        ("bad:\nret i8 0", "bad:\nbr label %caught"),
        ("caught:", "caught:\n%before = add i32 1, 2"),
        (
            "catchret from %pad",
            "call void @remelt_throw_int()\ncatchret from %pad",
        ),
        (
            "catchret from %pad to label %done",
            "catchret from %pad to label %caught",
        ),
        ("%pad", "%dest"),
        ("ptr @_TI1H)", "ptr @_TI1H) #invalid"),
        ("within none []", "within %pad []"),
        ("unwind to caller", "unwind label %bad"),
        ("within %sw", "within %e"),
        ("from %pad", "from %wrong"),
        ("from %e", "from %wrong"),
        ("[label %caught]", "[label %bad]"),
        ("ptr @_TI1H", "ptr @_TI1D"),
        ("i32 0, ptr %dest", "i32 8, ptr %dest"),
        ("i32 0, ptr %dest", "i32 16, ptr %dest"),
        ("%dest = alloca i32", "%dest = alloca ptr"),
        ("i32 0, ptr %dest", "i32 16, ptr null"),
        ("i32 4, i32 0 }", "i32 8, i32 0 }"),
        ("%dest", "%remelt.eh.fake"),
    ] {
        let bad = ir.replace(from, to);
        assert_ne!(bad, ir);
        assert!(parser::parse(&bad).is_err(), "{to}");
    }
}

#[test]
fn unnamed_integer_catches_discard_values_and_references() {
    for flags in [0, 8] {
        let ir = funclet_ir()
            .replace("i32 0, ptr %dest", &format!("i32 {flags}, ptr null"))
            .replace("%value = load i32, ptr %dest", "%value = add i32 0, 73");
        let module = parser::parse(&ir).unwrap();
        assert_eq!(interpreter::run(&module, "dispatch", &[], 500), Ok(78));
    }
}

fn rethrow_ir() -> String {
    let mut ir = funclet_ir().replace(
        "invoke void @remelt_throw_int()",
        "invoke void @replace_error()",
    );
    ir.push_str(
        r#"
define void @again() personality ptr @__CxxFrameHandler3 {
entry:
  %slot = alloca ptr, align 8
  invoke void @remelt_throw_int() to label %ok unwind label %switch
ok:
  ret void
switch:
  %tag = catchswitch within none [label %handler] unwind to caller
handler:
  %scope = catchpad within %tag [ptr @"??_R0H@8", i32 8, ptr %slot]
  %p = load ptr, ptr %slot
  %old = load i32, ptr %p
  %updated = add i32 %old, 3
  store i32 %updated, ptr %p
  call void @_CxxThrowException(ptr null, ptr null) #0 [ "funclet"(token %scope) ]
  unreachable
}
define void @replace_error() personality ptr @__CxxFrameHandler3 {
entry:
  %value = alloca i32
  %replacement = alloca i32
  invoke void @again() to label %ok unwind label %switch
ok:
  ret void
switch:
  %tag = catchswitch within none [label %handler] unwind to caller
handler:
  %scope = catchpad within %tag [ptr @"??_R0H@8", i32 0, ptr %value]
  %old = load i32, ptr %value
  %updated = add i32 %old, 2
  store i32 %updated, ptr %replacement
  call void @_CxxThrowException(ptr %replacement, ptr @_TI1H) #0 [ "funclet"(token %scope) ]
  unreachable
}
attributes #0 = { noreturn }
"#,
    );
    ir
}

#[test]
fn windows_rethrow_keeps_reference_writes_and_consumes_its_token() {
    let ir = rethrow_ir();
    let module = parser::parse(&ir).unwrap();
    assert_eq!(interpreter::run(&module, "dispatch", &[], 500), Ok(47));
    assert_eq!(
        interpreter::run(&module, "again", &[], 500),
        Err("uncaught exception".into())
    );
    for (from, to) in [
        ("token %scope", "token %tag"),
        ("token %scope", "token %other"),
        ("#0 [ \"funclet\"(token %scope) ]", "#0"),
        ("#0 [", "#1 ["),
        ("noreturn", "nounwind"),
        ("ptr null, ptr null", "ptr null, ptr @_TI1H"),
        ("ptr null, ptr null", "ptr %slot, ptr null"),
        ("ptr %replacement, ptr @_TI1H", "ptr %replacement, ptr null"),
        ("ptr %replacement, ptr @_TI1H", "ptr %scope, ptr @_TI1H"),
        ("ptr %replacement, ptr @_TI1H", "ptr %updated, ptr @_TI1H"),
        (
            "ptr %replacement, ptr @_TI1H",
            "ptr %replacement, ptr @_TI1N",
        ),
        ("  unreachable\n}", "  ret void\n}"),
        (
            "  %p = load ptr",
            "  %escape = extractvalue { ptr, i32 } %scope, 0\n  %p = load ptr",
        ),
    ] {
        let bad = ir.replace(from, to);
        assert_ne!(bad, ir);
        assert!(parser::parse(&bad).is_err(), "{to}");
    }
}

#[cfg(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc"))]
#[test]
fn native_windows_funclets() {
    use std::{env, fs, path::PathBuf, process::Command};
    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let path = env::temp_dir().join(format!("remelt-funclets-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let dir = Temp(path);
    let run = |name: &str, args: &[&str]| {
        let exe = if name.ends_with(".exe") {
            dir.0.join(name)
        } else {
            PathBuf::from(name)
        };
        let out = Command::new(exe)
            .args(args)
            .current_dir(&dir.0)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{name}: {}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    let ir = rethrow_ir();
    fs::write(dir.0.join("funclets.ll"), &ir).unwrap();
    fs::write(
        dir.0.join("driver.cpp"),
        r#"
#include <stdio.h>
extern "C" unsigned char dispatch();
int main() {
    for (int i = 0; i < 100; ++i) {
        unsigned char result = dispatch();
        if (result != 47) return 1;
        putchar(result);
    }
}
"#,
    )
    .unwrap();
    run(
        "clang++",
        &["-O2", "funclets.ll", "driver.cpp", "-o", "native.exe"],
    );
    let native = run("native.exe", &[]);
    assert_eq!(native, vec![47; 100]);
    let mut module = parser::parse(&ir).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut module);
            opt::narrow_unsigned(&mut module);
            opt::fold(&mut module);
        }
        let mut code = codegen::generate(&module).unwrap();
        code.push_str(
            r#"
fn main() {
    let mut m = Instance::new();
    for _ in 0..100 { print!("{}", m.run("dispatch",&[],500).unwrap() as u8 as char); }
}
"#,
        );
        fs::write(dir.0.join("translated.rs"), code).unwrap();
        run(
            "rustc",
            &[
                "--edition=2024",
                "-Dwarnings",
                "translated.rs",
                "-o",
                "translated.exe",
            ],
        );
        assert_eq!(run("translated.exe", &[]), native);
    }
}

fn reject_msvc_edits(ir: &str, changes: &[(&str, &str)]) {
    for &(from, to) in changes {
        let edited = ir.replacen(from, to, 1);
        assert_ne!(edited, ir, "missing {from}");
        let err = parser::parse(&edited).unwrap_err();
        assert!(err.starts_with("unsupported MSVC"), "{from} -> {to}: {err}");
    }
}

#[test]
fn eh_windows_abi_requires_unique_runtime_bindings() {
    let ir = rethrow_ir();
    for declaration in [
        "@_ZTIi = external constant ptr",
        "declare void @__cxa_end_catch()",
        "declare void @remelt.eh.drop.Guard(ptr)",
        "declare void @_CxxThrowException(ptr, ptr)",
        "declare i32 @__CxxFrameHandler3(...)",
        "define void @_CxxThrowException(ptr %a, ptr %b) {\nret void\n}",
        "attributes #0 = { nounwind }",
    ] {
        let bad = format!("{ir}\n{declaration}");
        assert_eq!(
            parser::parse(&bad).unwrap_err(),
            "unsupported MSVC funclet layout",
            "{declaration}"
        );
    }
    reject_msvc_edits(
        &ir,
        &[
            ("declare void @_CxxThrowException(ptr, ptr)", ""),
            ("declare i32 @__CxxFrameHandler3(...)", ""),
            (
                "personality ptr @__CxxFrameHandler3",
                "personality ptr @__gxx_personality_v0",
            ),
            ("attributes #0", "attributes #"),
            ("attributes #0", "attributes #invalid"),
        ],
    );
}

#[test]
fn eh_windows_direct_throw_and_catch_all() {
    let ir = funclet_ir()
        .replace("windows-msvc", "windows-msvc19.40")
        .replace("invoke void @relay() to label", "store i32 29, ptr %dest\ninvoke void @_CxxThrowException(ptr %dest, ptr @_TI1H)\n  to label");
    let m = parser::parse(&ir).unwrap();
    assert_eq!(interpreter::run(&m, "dispatch", &[], 500), Ok(29));
    let any = ir
        .replace(
            r#"ptr @"??_R0H@8", i32 0, ptr %dest"#,
            "ptr null, i32 64, ptr null",
        )
        .replace("%value = load i32, ptr %dest", "%value = add i32 90, 1");
    assert_eq!(
        interpreter::run(&parser::parse(&any).unwrap(), "dispatch", &[], 500),
        Ok(91)
    );
    reject_msvc_edits(
        &any,
        &[
            ("ptr null, i32 64, ptr null", "ptr null, i32 0, ptr null"),
            ("ptr null, i32 64, ptr null", "ptr null, i32 64, ptr %dest"),
            (
                "dispatch() personality ptr @__CxxFrameHandler3",
                "dispatch()",
            ),
            ("relay() personality ptr @__CxxFrameHandler3", "relay()"),
            ("[label %caught]", "[label %caught, label %bad]"),
            (
                "caught:",
                "%extra = catchswitch within none [label %caught] unwind to caller\ncaught:",
            ),
            ("caught:", "}\ncaught:"),
            ("catchret from %pad", "split:\ncatchret from %pad"),
            ("to label %done", "to label %done extra"),
            (
                "%pad = catchpad",
                "%nested = cleanuppad within none []\n%pad = catchpad",
            ),
            (
                "cleanupret from %e",
                "%other = cleanuppad within none []\ncleanupret from %e",
            ),
            (
                "%e = cleanuppad within none []",
                "%e = landingpad { ptr, i32 } cleanup",
            ),
            (
                "cleanupret from %e unwind to caller",
                "resume { ptr, i32 } %e",
            ),
        ],
    );
}

#[test]
fn eh_windows_destructor_requires_the_active_cleanup_token() {
    let ir = funclet_ir()
        .replace(
            "invoke void @remelt_throw_int()",
            r#"%guard = alloca i8
call void @"??1Guard@@QEAA@XZ"(ptr %guard) #1
invoke void @remelt_throw_int()"#,
        )
        .replace(
            "store i8 5, ptr @seen",
            r#"call void @"??1Guard@@QEAA@XZ"(ptr %guard) #1 [ "funclet"(token %e) ]"#,
        );
    let ir = format!(
        r#"{ir}
define linkonce_odr dso_local void @"??1Guard@@QEAA@XZ"(ptr %self) unnamed_addr #1 {{
  %old = load i8, ptr @seen
  %new = add i8 %old, 2
  store i8 %new, ptr @seen
  ret void
}}
attributes #1 = {{ nounwind }}
"#
    );
    // One ordinary call and one bundled call execute on the same path.
    assert_eq!(
        interpreter::run(&parser::parse(&ir).unwrap(), "dispatch", &[], 500),
        Ok(41)
    );
    reject_msvc_edits(
        &ir,
        &[
            ("Guard@@", "Bad Name@@"),
            ("nounwind", "noreturn"),
            ("unnamed_addr #1", "unnamed_addr #2"),
            ("token %e", "token %other"),
            (r#" [ "funclet"(token %e) ]"#, ""),
            ("#1\ninvoke", "#1 [ \"funclet\"(token %e) ]\ninvoke"),
            (
                "catchret from %pad",
                "call void @\"??1Guard@@QEAA@XZ\"(ptr %dest) #1 [ \"funclet\"(token %pad) ]\ncatchret from %pad",
            ),
        ],
    );
}

#[test]
fn eh_windows_limits_attribute_groups_and_instruction_length() {
    use std::fmt::Write;
    let mut ir = funclet_ir();
    for id in 0..16384 {
        writeln!(ir, "attributes #{id} = {{ nounwind }}").unwrap();
    }
    assert_eq!(
        interpreter::run(&parser::parse(&ir).unwrap(), "dispatch", &[], 500),
        Ok(42)
    );
    ir.push_str("attributes #16384 = { nounwind }\n");
    assert_eq!(
        parser::parse(&ir).unwrap_err(),
        "unsupported MSVC funclet layout"
    );
    let long = funclet_ir().replace(
        "store i32 37",
        &format!("store i32 {}37", " ".repeat(65536)),
    );
    assert_eq!(
        parser::parse(&long).unwrap_err(),
        "unsupported MSVC funclet layout"
    );
}
