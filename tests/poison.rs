#![forbid(unsafe_code)]
//! Contract for explicit poison on PHI edges. The current lowering guards
//! ordinary consumers eagerly and allows freeze to choose a zero payload.
use remelt::{codegen, interpreter, opt, parser};
use std::{env, fmt::Write, fs, path::PathBuf, process::Command};

const IR: &str = r#"
define i32 @multiply_add(i1 %bad, i1 %observe) {
  %x = select i1 %bad, float poison, float 2.0
  %p = call float @llvm.fma.f32(float 3.0, float 4.0, float %x)
  %q = call float @llvm.floor.f32(float %p)
  %bits = bitcast float %q to i32
  %result = select i1 %observe, i32 %bits, i32 19
  ret i32 %result
}
define i32 @literal_fp(i1 %observe) {
  %p = call double @llvm.sqrt.f64(double poison)
  %a = fmul double poison, undef
  %x = call double @llvm.fma.f64(double %p, double %a, double poison)
  %b = fcmp oeq double %x, poison
  %c = select i1 %b, i32 1, i32 2
  %d = shl i32 undef, poison
  %e = add i32 %c, %d
  %result = select i1 %observe, i32 %e, i32 34
  ret i32 %result
}
define i8 @literal(i1 %take) {
  %bad = add i8 poison, 1
  %count = call i8 @llvm.ctpop.i8(i8 %bad)
  %ok = sub i8 19, undef
  %result = select i1 %take, i8 %count, i8 %ok
  ret i8 %result
}
define i32 @float_chain(i1 %bad, i1 %use) {
  %x = xor i32 7, poison
  %y = select i1 %bad, i32 %x, i32 5
  %a = sitofp i32 %y to double
  %b = fneg double %a
  %c = fadd double %b, 7.0
  %d = fptrunc double %c to float
  %e = bitcast float %d to i32
  %result = select i1 %use, i32 %e, i32 23
  ret i32 %result
}
define i8 @propagate(i1 %bad, i1 %keep) {
  %x = select i1 %bad, i8 poison, i8 7
  %sum = add i8 %x, 9
  %y = select i1 %keep, i8 %sum, i8 42
  %stable = freeze i8 %y
  ret i8 %stable
}

define i8 @undef_true(i1 %take) {
  %x = select i1 %take, i8 undef, i8 7
  ret i8 %x
}

define i8 @undef_false(i1 %take) {
  %x = select i1 %take, i8 21, i8 undef
  ret i8 %x
}

define i8 @undef_condition() {
  %x = select i1 undef, i8 poison, i8 15
  ret i8 %x
}

define i8 @constant_choice(i1 %take) {
  %bad = shl i8 1, 8
  %sum = add i8 %bad, 9
  %r = select i1 %take, i8 %sum, i8 29
  ret i8 %r
}

define i8 @constant_freeze(i8 %x) {
  %bad = ashr i8 %x, -1
  %r = freeze i8 %bad
  ret i8 %r
}

define i8 @constant_dead() {
  %bad = lshr i64 1, 64
  ret i8 13
}

define i8 @constant_store(ptr %out) {
  %bad = lshr i8 1, 9
  store i8 %bad, ptr %out
  ret i8 42
}

define i8 @safe_shift(i8 %n) {
  %big = icmp uge i8 %n, 8
  %v = shl i8 1, %n
  %r = select i1 %big, i8 0, i8 %v
  ret i8 %r
}

define i8 @inherited(i1 %bad) {
  %x = select i1 %bad, i8 poison, i8 4
  %y = select i1 %bad, i8 poison, i8 1
  %v = lshr i8 %x, %y
  %r = freeze i8 %v
  ret i8 %r
}

define i8 @dead() {
entry:
  br label %join
join:
  %p = phi i8 [ poison, %entry ]
  ret i8 42
}

define i8 @choose(i1 %take) {
entry:
  br label %join
join:
  %p = phi i8 [ poison, %entry ]
  %v = select i1 %take, i8 %p, i8 7
  ret i8 %v
}

define i8 @choose_other(i1 %take) {
entry:
  br label %join
join:
  %p = phi i8 [ poison, %entry ]
  %v = select i1 %take, i8 11, i8 %p
  ret i8 %v
}

define i8 @downstream(i1 %bad, i1 %forward) {
entry:
  br i1 %bad, label %left, label %right
left:
  br label %merge
right:
  br label %merge
merge:
  %a = phi i8 [ poison, %left ], [ 0, %right ]
  br i1 %forward, label %exit, label %other
other:
  br label %exit
exit:
  %b = phi i8 [ %a, %merge ], [ 19, %other ]
  ret i8 %b
}

define i8 @swap(i8 %count) {
entry:
  br label %loop
loop:
  %a = phi i8 [ poison, %entry ], [ %b, %step ]
  %b = phi i8 [ 53, %entry ], [ %a, %step ]
  %i = phi i8 [ 0, %entry ], [ %next, %step ]
  %done = icmp eq i8 %i, %count
  br i1 %done, label %exit, label %step
step:
  %next = add i8 %i, 1
  br label %loop
exit:
  ret i8 %a
}

define i8 @frozen(i1 %bad) {
entry:
  br i1 %bad, label %left, label %right
left:
  br label %merge
right:
  br label %merge
merge:
  %p = phi i8 [ poison, %left ], [ 17, %right ]
  %x = freeze i8 %p
  %y = add i8 %x, %x
  ret i8 %y
}

define i8 @condition() {
entry:
  br label %join
join:
  %p = phi i1 [ poison, %entry ]
  %v = select i1 %p, i8 1, i8 1
  ret i8 %v
}

define i8 @branch() {
entry:
  br label %join
join:
  %p = phi i1 [ poison, %entry ]
  br i1 %p, label %yes, label %no
yes:
  ret i8 1
no:
  ret i8 0
}

define i8 @arithmetic() {
entry:
  br label %join
join:
  %p = phi i8 [ poison, %entry ]
  %sum = add i8 %p, 1
  ret i8 %sum
}

define i8 @argument() {
entry:
  br label %join
join:
  %p = phi i8 [ poison, %entry ]
  %r = call i8 @swap(i8 %p)
  ret i8 %r
}

define i8 @store_guard(ptr %out) {
entry:
  store i8 99, ptr %out
  br label %join
join:
  %p = phi i8 [ poison, %entry ]
  store i8 %p, ptr %out
  ret i8 0
}
"#;

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn interpreted_and_compiled_poison_guards() {
    let dir = env::temp_dir().join(format!("remelt-poison-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let tmp = Temp(dir);
    let mut module = parser::parse(IR).unwrap();
    let trap = Err("poison consumed");
    let cases: &[(&str, &[u64], Result<u64, &str>)] = &[
        ("multiply_add", &[0, 1], Ok(0x41600000)),
        ("multiply_add", &[1, 0], Ok(19)),
        ("multiply_add", &[1, 1], trap),
        ("literal_fp", &[0], Ok(34)),
        ("literal_fp", &[1], trap),
        ("literal", &[1], trap),
        ("literal", &[0], Ok(19)),
        ("float_chain", &[0, 1], Ok(0x40000000)),
        ("float_chain", &[1, 0], Ok(23)),
        ("float_chain", &[1, 1], trap),
        ("propagate", &[0, 1], Ok(16)),
        ("propagate", &[1, 1], Ok(0)),
        ("propagate", &[1, 0], Ok(42)),
        ("undef_true", &[0], Ok(7)),
        ("undef_true", &[1], Ok(0)),
        ("undef_false", &[0], Ok(0)),
        ("undef_false", &[1], Ok(21)),
        ("undef_condition", &[], Ok(15)),
        ("constant_choice", &[0], Ok(29)),
        ("constant_choice", &[1], trap),
        ("constant_freeze", &[128], Ok(0)),
        ("constant_dead", &[], Ok(13)),
        ("safe_shift", &[7], Ok(128)),
        ("safe_shift", &[8], Ok(0)),
        ("safe_shift", &[255], Ok(0)),
        ("inherited", &[1], Ok(0)),
        ("inherited", &[0], Ok(2)),
        ("dead", &[], Ok(42)),
        ("choose", &[0], Ok(7)),
        ("choose", &[1], trap),
        ("choose_other", &[0], trap),
        ("choose_other", &[1], Ok(11)),
        ("downstream", &[0, 0], Ok(19)),
        ("downstream", &[1, 0], Ok(19)),
        ("downstream", &[0, 1], Ok(0)),
        ("downstream", &[1, 1], trap),
        ("swap", &[0], trap),
        ("swap", &[1], Ok(53)),
        ("swap", &[2], trap),
        ("swap", &[3], Ok(53)),
        ("swap", &[14], trap),
        ("swap", &[15], Ok(53)),
        ("frozen", &[0], Ok(34)),
        ("frozen", &[1], Ok(0)),
        ("condition", &[], trap),
        ("branch", &[], trap),
        ("arithmetic", &[], trap),
        ("argument", &[], trap),
    ];
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut module);
            opt::fold(&mut module);
        }
        let mut source = codegen::generate(&module).unwrap();
        source.push_str("\nfn main(){\n");
        for &(name, args, expected) in cases {
            assert_eq!(
                interpreter::run(&module, name, args, 1000),
                expected.map_err(String::from),
                "{name} {args:?}"
            );
            writeln!(source,"assert_eq!(run({name:?}, &{args:?}, 1000), Result::<u64,&str>::{expected:?}.map_err(String::from));").unwrap();
        }
        let mut bytes = [41u8];
        assert_eq!(
            interpreter::run_with_buffer(&module, "store_guard", &mut bytes, &[], 1000),
            trap.map_err(String::from)
        );
        assert_eq!(
            interpreter::run_with_buffer(&module, "constant_store", &mut bytes, &[], 1000),
            trap.map_err(String::from)
        );
        assert_eq!(bytes, [41]);
        source.push_str(r#"
            let mut bytes=[41u8];
            assert_eq!(run_with_buffer("store_guard",&mut bytes,&[],1000),Err("poison consumed".into()));
            assert_eq!(run_with_buffer("constant_store",&mut bytes,&[],1000),Err("poison consumed".into()));
            assert_eq!(bytes,[41]);
        }
        "#);
        let file = tmp.0.join("poison.rs");
        let exe = tmp
            .0
            .join(format!("check-{optimized}{}", env::consts::EXE_SUFFIX));
        fs::write(&file, source).unwrap();
        let mut compiler = Command::new("rustc");
        if cfg!(target_os = "linux") {
            compiler.args(["-C", "link-arg=-fuse-ld=mold"]);
        }
        if optimized {
            compiler.arg("-O");
        }
        assert!(
            compiler
                .args(["--edition=2024", "-Dwarnings"])
                .arg(file)
                .arg("-o")
                .arg(&exe)
                .status()
                .unwrap()
                .success()
        );
        assert!(Command::new(exe).status().unwrap().success());
    }
}

#[test]
fn shadow_registers_respect_the_lowering_budget() {
    let mut ir = String::from(
        "define i8 @f(i1 %c) {\nentry:\nbr label %next\nnext:\n%p = phi i8 [ poison, %entry ]\n",
    );
    for i in 0..8192 {
        writeln!(ir, "%v{i} = select i1 %c, i8 %p, i8 0").unwrap();
    }
    ir.push_str("ret i8 1\n}");
    assert!(
        parser::parse(&ir)
            .unwrap_err()
            .contains("too many registers after poison lowering")
    );
}

#[test]
fn llvm_constant_shift_refinements_agree_on_defined_observations() {
    let ir = r#"
define i32 @main() {
  %a = shl i32 1, 32
  %b = lshr i32 42, -1
  %c = ashr i32 -123, 99
  %v = select i1 false, i32 %a, i32 17
  %w = select i1 true, i32 %v, i32 %b
  %f = freeze i32 %c
  %zero = xor i32 %f, %f
  %r = add i32 %zero, %w
  ret i32 %r
}
"#;
    let dir = env::temp_dir().join(format!("remelt-constant-shift-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let tmp = Temp(dir);
    let dir = &tmp.0;
    fs::write(dir.join("shift.ll"), ir).unwrap();
    assert!(
        Command::new("llvm-as")
            .current_dir(dir)
            .args(["shift.ll", "-o", "shift.bc"])
            .status()
            .unwrap()
            .success()
    );
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    let mut cc = Command::new(clang);
    if cfg!(target_os = "linux") {
        cc.arg("-fuse-ld=mold");
    }
    assert!(
        cc.current_dir(dir)
            .args(["-O2", "shift.bc", "-o", "native"])
            .status()
            .unwrap()
            .success()
    );
    let native = Command::new(dir.join("native"))
        .status()
        .unwrap()
        .code()
        .unwrap();
    assert_eq!(native, 17);
    let mut m = parser::parse(ir).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::fold(&mut m);
        }
        assert_eq!(interpreter::run(&m, "main", &[], 100), Ok(native as u64));
    }
}

#[test]
fn only_unreferenced_plain_internal_integer_formals_can_discard_poison() {
    let ir = r#"target triple = "x86_64-pc-linux-gnu"
define internal i64 @scalar(i64 %v, i64 %unused) {
    ret i64 %v
}
define private { i64, i64 } @pair(i64 %unused, i64 %x) {
    %r = insertvalue { i64, i64 } { i64 0, i64 7 }, i64 %x, 0
    ret { i64, i64 } %r
}
define i64 @probe(i64 %a) {
    %v = call i64 @scalar(i64 %a, i64 poison)
    %pair = call { i64, i64 } @pair(i64 poison, i64 %v)
    %first = extractvalue { i64, i64 } %pair, 0
    ret i64 %first
}"#;
    let m = parser::parse(ir).unwrap();
    assert_eq!(interpreter::run(&m, "probe", &[71], 500), Ok(71));
    for (direct, indirect) in [
        (
            "%v = call i64 @scalar",
            "%f = select i1 true, ptr @scalar, ptr null\n    %v = call i64 %f",
        ),
        (
            "%pair = call { i64, i64 } @pair",
            "%f = select i1 true, ptr @pair, ptr null\n    %pair = call { i64, i64 } %f",
        ),
    ] {
        let via_register = ir.replace(direct, indirect);
        assert!(parser::parse(&via_register).is_err());
        let concrete = parser::parse(&via_register.replace("i64 poison", "i64 0")).unwrap();
        assert_eq!(interpreter::run(&concrete, "probe", &[71], 500), Ok(71));
    }
    for (from, to) in [
        ("internal ", ""),
        ("private ", ""),
        ("ret i64 %v", "ret i64 %unused"),
        ("i64 %x, 0", "i64 %unused, 0"),
        ("i64 %unused", "i64 noundef %unused"),
        ("i64 poison", "i64 noundef poison"),
        ("i64 poison", "i64 undef"),
        ("i64 %a, i64 poison", "i64 poison, i64 %a"),
        ("i64 poison, i64 %v", "i64 %v, i64 poison"),
    ] {
        assert!(
            parser::parse(&ir.replace(from, to)).is_err(),
            "{from} => {to}"
        );
    }
}
