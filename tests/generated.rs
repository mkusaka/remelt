#![forbid(unsafe_code)]

use remelt::{Function, Inst::*, Module, Val::*, codegen::generate};
use std::process::Command;
use std::{env, fs};

#[test]
fn standalone_safe_rust_handles_calls_and_parallel_phi() {
    let m = Module {
        globals: vec![],
        writable: vec![],
        functions: vec![
            Function {
                variadic: false,
                name: "swap".into(),
                args: vec![32, 32],
                ret: 32,
                regs: 9,
                blocks: vec![
                    vec![Br(1)],
                    vec![
                        Phi(2, vec![(0, Reg(0)), (1, Reg(3))]),
                        Phi(3, vec![(0, Reg(1)), (1, Reg(2))]),
                        Phi(4, vec![(0, Imm(0)), (1, Imm(1))]),
                        Cond(Reg(4), 2, 1),
                    ],
                    vec![
                        Alloca(5, 8),
                        Gep(6, Reg(5), 4, 32, Imm(1)),
                        Store(32, Reg(2), Reg(6)),
                        Call(Some(7), 1, vec![Reg(6)]),
                        Call(Some(8), 2, vec![Reg(7)]),
                        Ret(Some(Reg(8))),
                    ],
                ],
            },
            Function {
                variadic: false,
                name: "read".into(),
                args: vec![64],
                ret: 32,
                regs: 2,
                blocks: vec![vec![Load(1, 32, Reg(0)), Ret(Some(Reg(1)))]],
            },
            Function {
                variadic: false,
                name: "inc".into(),
                args: vec![32],
                ret: 32,
                regs: 2,
                blocks: vec![vec![
                    Bin(1, "add".into(), 32, Reg(0), Imm(1)),
                    Ret(Some(Reg(1))),
                ]],
            },
            Function {
                variadic: false,
                name: "recurse".into(),
                args: vec![],
                ret: 0,
                regs: 0,
                blocks: vec![vec![Call(None, 3, vec![]), Ret(None)]],
            },
        ],
    };
    let mut code = generate(&m).unwrap();
    assert!(code.contains("(r[2],r[3],r[4],)=match fr.prev"));
    assert!(!code.contains("phis.push("));
    code.push_str(
        r#"
fn main() {
    assert_eq!(run("swap", &[5,41], 100), Ok(42));
    assert_eq!(run("swap", &[5,41], 1).unwrap_err(), "out of fuel");
    assert!(run("swap", &[5], 100).is_err());
    assert!(run("read", &[0], 100).is_err());
    assert!(run("recurse", &[], 10000).is_err());
    assert!(run("unknown", &[], 100).is_err());
    assert_eq!(run("inc", &[u64::MAX], 100), Ok(0));
}
"#,
    );

    build_and_run(&code, "dispatcher");

    // The same values in a different predecessor order still swap in parallel.
    let mut reordered = m;
    if let Phi(_, edges) = &mut reordered.functions[0].blocks[1][1] {
        edges.reverse();
    }
    let mut fallback = generate(&reordered).unwrap();
    assert!(fallback.contains("phis.push("));
    fallback.push_str(r#"fn main(){assert_eq!(run("swap",&[5,41],100),Ok(42));}"#);
    build_and_run(&fallback, "reordered");
}

#[test]
fn scalar_module_needs_no_guest_frames() {
    let mut module = remelt::parser::parse(
        r#"
define i32 @affine(i32 %n) {
  %a = mul i32 %n, 5
  %b = add i32 %a, 11
  ret i32 %b
}
define i32 @promoted(i32 %x) {
  %slot = alloca i32
  store i32 %x, ptr %slot
  %value = load i32, ptr %slot
  ret i32 %value
}
define i64 @signed(i8 %x) {
  %wide = sext i8 %x to i64
  %negative = icmp slt i64 %wide, 0
  %answer = select i1 %negative, i64 %wide, i64 0
  ret i64 %answer
}
"#,
    )
    .unwrap();
    assert_eq!(remelt::opt::promote(&mut module), 3);
    let mut code = generate(&module).unwrap();
    assert!(!code.contains("struct Frame"));
    assert!(code.contains("let mut r = [0u64;"));
    code.push_str(
        r#"
fn main() {
    for n in 0..=65535 {
        assert_eq!(run("affine", &[n], 3), Ok(n*5 + 11));
        assert_eq!(entry_0(&[n], 3), Ok(n*5 + 11));
    }
    assert_eq!(run("affine", &[u64::MAX], 3), Ok(6));
    assert_eq!(NAME_0, "affine");
    assert_eq!(NAME_1, "promoted");
    assert_eq!(entry_1(&[42], 3), Err("out of fuel"));
    assert_eq!(run("promoted", &[42], 4), Ok(42));
    assert_eq!(run("promoted", &[42], 3).unwrap_err(), "out of fuel");
    assert_eq!(run("signed", &[255], 4), Ok(u64::MAX));
    assert_eq!(run("signed", &[15], 4), Ok(0));
    assert_eq!(run("signed", &[255], 3).unwrap_err(), "out of fuel");
    assert!(run("affine", &[], 3).is_err());
}
"#,
    );
    build_and_run(&code, "scalar");
}

fn build_and_run(code: &str, suffix: &str) {
    let dir = env::temp_dir().join(format!("remelt-generated-{suffix}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let src = dir.join("output.rs");
    let exe = dir.join(format!("output{}", env::consts::EXE_SUFFIX));
    fs::write(&src, code).unwrap();
    let mut compiler = Command::new("rustc");
    if suffix.starts_with("bench-") {
        compiler.arg("-O");
    }
    if cfg!(target_os = "linux") {
        compiler.args(["-C", "link-arg=-fuse-ld=mold"]);
    }
    let built = compiler
        .args(["--edition=2024", "-Dwarnings"])
        .arg(src)
        .arg("-o")
        .arg(&exe)
        .status()
        .unwrap();
    assert!(built.success());
    let status = Command::new(&exe).status().unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert!(status.success());
}

/// Diagnostic only. A second function forces the general backend for the same kernel.
#[test]
#[ignore = "local release-mode benchmark"]
fn affine_benchmark() {
    for (label, extra) in [
        ("scalar", ""),
        (
            "general",
            "define void @frame() {\n %a = alloca i8\n ret void\n}\n",
        ),
    ] {
        let ir = format!(
            "define i32 @affine(i32 %n) {{\n %a = mul i32 %n, 5\n %b = add i32 %a, 11\n ret i32 %b\n}}\n{extra}"
        );
        let module = remelt::parser::parse(&ir).unwrap();
        let mut code = generate(&module).unwrap();
        code.push_str(
            r#"
fn main() {
    use std::hint::black_box;
    let mut timings = [0; 7];
    for sample in &mut timings {
        let start = std::time::Instant::now();
        let mut total = 0u64;
        for n in 0..1_000_000 {
            total += run(black_box("affine"), &[black_box(n)], 3).unwrap();
        }
        *sample = start.elapsed().as_nanos();
        assert_eq!(total, 2_500_008_500_000);
    }
    timings.sort_unstable();
    println!("{} ns per call", timings[3] as f64 / 1_000_000.0);
}
"#,
        );
        println!("{label}");
        build_and_run(&code, &format!("bench-{label}"));
    }
}

#[test]
fn bulk_memory_preserves_byte_state_and_charges_fuel() {
    let module = Module {
        globals: vec![],
        writable: vec![],
        functions: vec![Function {
            variadic: false,
            name: "bulk".into(),
            args: vec![8],
            ret: 32,
            regs: 5,
            blocks: vec![vec![
                Alloca(1, 4),
                Alloca(2, 4),
                Fill(Reg(1), Reg(0), Imm(4)),
                Store(8, Imm(127), Reg(1)),
                Copy(Reg(2), Reg(1), Imm(4), false),
                Gep(3, Reg(2), 1, 32, Imm(1)),
                Copy(Reg(3), Reg(2), Imm(3), true),
                Load(4, 32, Reg(2)),
                Ret(Some(Reg(4))),
            ]],
        }],
    };
    let mut code = generate(&module).unwrap();
    code.push_str(
        r#"
fn main() {
    assert_eq!(run("bulk", &[0xaa], 20), Ok(0xaaaa7f7f));
    assert_eq!(run("bulk", &[0xaa], 19).unwrap_err(), "out of fuel");
    let mut m = Machine::new(100);
    let a = m.alloc(4).unwrap();
    let b = m.alloc(4).unwrap();
    m.fill(a,0xff,4).unwrap();
    assert!(m.copy(a+1,a,3,false).is_err());
    assert!(m.copy(a+1,b,4,true).is_err());
    assert_eq!(m.load(a,32),Ok(0xffffffff));
    m.copy(a,b,4,false).unwrap();
    assert!(m.load(a,8).is_err());
    m.copy(a,a,4,false).unwrap();
    m.copy(0,0,0,false).unwrap();
    m.fill(0,0,0).unwrap();
    assert!(m.fill(a,0,u64::MAX).is_err());
}
"#,
    );
    build_and_run(&code, "bulk");
}

#[test]
fn acyclic_order_follows_edges_not_source_order() {
    let m = remelt::parser::parse(
        "define i32 @choose(i32 %x) {
entry:
 %test = icmp ult i32 %x, 10
 br i1 %test, label %small, label %large
exit:
 %a = phi i32 [ %sum, %small ], [ %diff, %large ]
 ret i32 %a
small:
 %sum = add i32 %x, 1
 br label %exit
large:
 %diff = sub i32 %x, 1
 br label %exit
}",
    )
    .unwrap();
    let mut s = generate(&m).unwrap();
    assert!(s.contains("fn dag0("));
    assert!(!s.contains("struct Frame"));
    s.push_str(
        r#"
 fn main(){
   assert_eq!(run_with_buffer("choose", &mut [0; 2], &[], 10), Ok(1));
   for n in [15,16,127,128,65535] {
     let args = vec![1;n];
     assert_eq!(run_with_buffer("choose", &mut [0;2], &args, 10),Err("argument count".into()));
     assert_eq!(run_with_buffer("absent", &mut [0;2], &args, 10),Err("unknown function".into()));
     assert_eq!(run_with_buffer("absent", &mut [0;2], &args, 1),Err("out of fuel".into()));
   }
   assert_eq!(run_with_buffer("choose", &mut [0; 2], &[], 9), Err("out of fuel".into()));
   for x in 0..=255 {
     assert_eq!(run("choose",&[x],6),Ok(if x<10{x+1}else{x-1}));
     assert_eq!(entry_0(&[x],6),Ok(if x<10{x+1}else{x-1}));
     assert_eq!(entry_0(&[x],5),Err("out of fuel"));
     assert_eq!(run("choose",&[x],5),Err("out of fuel".into()));
   }
 }"#,
    );
    build_and_run(&s, "dag");
}

#[test]
fn fused_multiply_add_preserves_the_low_product() {
    let m = remelt::parser::parse(
        "define float @fused(float %a, float %b, float %c) {
 %r = call float @llvm.fma.f32(float %a, float %b, float %c)
 ret float %r
}
declare float @llvm.fma.f32(float, float, float)",
    )
    .unwrap();
    let eps = f32::EPSILON;
    let args = [1.0 + eps, 1.0 - eps, -1.0].map(|v| u64::from(v.to_bits()));
    let expected = u64::from((-eps * eps).to_bits());
    assert_eq!(
        remelt::interpreter::run(&m, "fused", &args, 2),
        Ok(expected)
    );
    let mut s = generate(&m).unwrap();
    s.push_str(&format!(
        "fn main(){{assert_eq!(run(\"fused\",&{args:?},2),Ok({expected}));}}"
    ));
    build_and_run(&s, "fma");
}

#[test]
fn freeze_and_unreachable_follow_the_selected_edge() {
    let m = remelt::parser::parse(
        "define i8 @f(i1 %ok) {
 br i1 %ok, label %a, label %b
a:
 %v = freeze i8 undef
 %x = xor i8 %v, %v
 ret i8 %x
b:
 unreachable
}",
    )
    .unwrap();
    assert_eq!(
        remelt::interpreter::run(&m, "f", &[0], 8).unwrap_err(),
        "reached unreachable"
    );
    let mut s = generate(&m).unwrap();
    s.push_str(
        r#"
 fn main(){
     assert_eq!(run("f",&[0],8).unwrap_err(),"reached unreachable");
     assert_eq!(run("f",&[1],8),Ok(0));
 }"#,
    );
    build_and_run(&s, "freeze");
}

#[test]
fn constant_tables_are_readable_but_not_writable() {
    let input = r#"
@text = private unnamed_addr constant [5 x i8] c"A;\22\5C\00", align 1
@table = internal unnamed_addr constant [3 x i32] [i32 11, i32 -1, i32 42], align 4
define i8 @byte(i64 %i) {
 %p = getelementptr inbounds [5 x i8], ptr @text, i64 0, i64 %i
 %b = load i8, ptr %p
 ret i8 %b
}
define i32 @read(i64 %i) {
 %p = getelementptr inbounds [3 x i32], ptr @table, i64 0, i64 %i
 %v = load i32, ptr %p
 ret i32 %v
}
define void @write() {
 store i32 7, ptr @table
 ret void
}
define i32 @caller() {
 %v = call i32 @read(i64 2)
 ret i32 %v
}
define void @copy(ptr %dst) {
 call void @llvm.memcpy.p0.p0.i64(ptr %dst, ptr @text, i64 5, i1 false)
 ret void
}
"#;
    let m = remelt::parser::parse(input).unwrap();
    let run = |name: &str, args: &[u64], fuel| remelt::interpreter::run(&m, name, args, fuel);
    for (i, b) in [65, 59, 34, 92, 0].into_iter().enumerate() {
        assert_eq!(run("byte", &[i as u64], 20), Ok(b));
    }
    assert_eq!(run("read", &[1], 20), Ok(4294967295));
    assert_eq!(run("caller", &[], 22), Ok(42));
    assert!(run("caller", &[], 21).is_err());
    assert!(run("write", &[], 25).is_err());
    assert!(run("read", &[3], 25).is_err());
    let mut bytes = [0; 5];
    remelt::interpreter::run_with_buffer(&m, "copy", &mut bytes, &[], 34).unwrap();
    assert_eq!(bytes, [65, 59, 34, 92, 0]);
    let mut s = generate(&m).unwrap();
    s.push_str(
        r#"
fn main(){
    assert_eq!(run("caller",&[],22),Ok(42));
    assert!(run("caller",&[],21).is_err());
    assert_eq!(run("read",&[0],20),Ok(11));
    assert_eq!(run("read",&[1],20),Ok(4294967295));
    assert!(run("write",&[],25).is_err());
    assert!(run("read",&[3],25).is_err());
    let mut bytes=[0;5];
    run_with_buffer("copy",&mut bytes,&[],34).unwrap();
    assert_eq!(bytes,[65,59,34,92,0]);
}
"#,
    );
    build_and_run(&s, "tables");
}

#[test]
fn heap_lifetimes_cross_frames_but_end_at_free() {
    let input = r#"
declare ptr @malloc(i64)
declare ptr @calloc(i64, i64)
declare ptr @realloc(ptr, i64)
declare void @free(ptr)
define ptr @make(i8 %x) {
 %p = call ptr @calloc(i64 2, i64 4)
 store i8 %x, ptr %p
 ret ptr %p
}
define i32 @read(i8 %x) {
 %p = call ptr @make(i8 %x)
 %q = call ptr @realloc(ptr %p, i64 12)
 %result = load i32, ptr %q
 call void @free(ptr %q)
 ret i32 %result
}
define i8 @expired() {
 %p = call ptr @malloc(i64 1)
 store i8 13, ptr %p
 call void @free(ptr %p)
 %bad = load i8, ptr %p
 ret i8 %bad
}
define void @overflow() {
 %p = call ptr @calloc(i64 -1, i64 2)
 call void @free(ptr %p)
 ret void
}
"#;
    let m = remelt::parser::parse(input).unwrap();
    let run = |name: &str, args: &[u64]| remelt::interpreter::run(&m, name, args, 256);
    assert_eq!(run("read", &[255]), Ok(255));
    assert!(run("expired", &[]).is_err());
    assert_eq!(run("overflow", &[]).unwrap_err(), "allocation overflow");
    let mut source = generate(&m).unwrap();
    source.push_str(
        r#"
fn main(){
 for n in 0..=255{assert_eq!(run("read",&[n],256),Ok(n));}
 assert!(run("expired",&[],256).is_err());
 assert_eq!(run("overflow",&[],256).unwrap_err(),"allocation overflow");
}
"#,
    );
    build_and_run(&source, "heap");
}

#[test]
fn scalar_loops_use_fixed_registers_and_charge_every_iteration() {
    let module = remelt::parser::parse(concat!(
        include_str!("../examples/triangular.ll"),
        r#"
define i64 @swap(i64 %x, i64 %y, i32 %n) {
entry:
  br label %header
exit:
  ret i64 %a
header:
  %a = phi i64 [ %x, %entry ], [ %b, %header ]
  %b = phi i64 [ %y, %entry ], [ %a, %header ]
  %i = phi i32 [ %n, %entry ], [ %dec, %header ]
  %dec = sub i32 %i, 1
  %again = icmp ne i32 %i, 0
  br i1 %again, label %header, label %exit
}
define void @forever() {
  br label %spin
spin:
  br label %spin
}
"#
    ))
    .unwrap();
    let mut code = generate(&module).unwrap();
    assert!(!code.contains("struct Frame"));
    assert!(!code.contains("struct Machine"));
    assert!(code.contains("continue;"));
    code.push_str(
        r#"
fn main() {
    for n in 0..=128 {
        let fuel = 6 + 7*n;
        assert_eq!(entry_0(&[n], fuel), Ok(n*(n+1)/2));
        assert_eq!(entry_0(&[n], fuel-1), Err("out of fuel"));
        let cost = 8 + 6*n;
        let args = [23, 91, n+(1<<32)];
        let expected = if n%2==0 {23} else {91};
        assert_eq!(entry_1(&args, cost), Ok(expected));
        assert_eq!(run("swap", &args, cost), Ok(expected));
        assert_eq!(entry_1(&args, cost-1), Err("out of fuel"));
    }
    assert_eq!(entry_2(&[], 10000), Err("out of fuel"));
}
"#,
    );
    build_and_run(&code, "loops");
}

#[test]
fn dense_dispatch_splits_by_total_instructions_and_preserves_fuel() {
    let mut m = remelt::parser::parse(
        "define i32 @outer(i32 %n) {
  %r = call i32 @inc(i32 %n)
  ret i32 %r
}
define i32 @inc(i32 %n) {
  %r = add i32 %n, 1
  ret i32 %r
}",
    )
    .unwrap();
    for f in &mut m.functions {
        f.blocks[0].splice(0..0, std::iter::repeat_n(Nop, 2046));
    }
    assert!(!generate(&m).unwrap().contains("fn step_0_0("));
    m.functions[0].blocks[0].insert(0, Nop);
    let mut code = generate(&m).unwrap();
    assert!(code.contains("fn step_0_0("));
    assert!(code.contains("fn step_1_0("));
    for fuel in [4096, 4097] {
        let expected = remelt::interpreter::run(&m, "outer", &[41], fuel);
        assert_eq!(expected.is_ok(), fuel == 4097);
    }
    code.push_str(
        r#"
fn main() {
    assert_eq!(run("outer", &[41], 4097), Ok(42));
    assert_eq!(run("outer", &[41], 4096).unwrap_err(), "out of fuel");
}
"#,
    );
    build_and_run(&code, "dense_dispatch");
}

#[test]
fn large_dispatch_crosses_groups_and_returns_to_continuations() {
    use std::fmt::Write;
    let mut ir = String::from("define i32 @outer(i32 %x) {\nentry:\n br label %b0\n");
    for i in 0..256 {
        writeln!(ir, "b{i}:").unwrap();
        if i == 31 {
            ir.push_str(" %a = call i32 @plus(i32 %x)\n %v = call i32 @plus(i32 %a)\n");
        }
        if i == 32 {
            ir.push_str(" %p = phi i32 [ %v, %b31 ]\n");
        }
        if i < 255 {
            writeln!(ir, " br label %b{}", i + 1).unwrap();
        } else {
            ir.push_str(" ret i32 %p\n");
        }
    }
    ir.push_str("}\ndefine i32 @plus(i32 %x) {\n %r = add i32 %x, 1\n ret i32 %r\n}\n");
    ir.push_str(
        r#"define i64 @sum(i64 %n) {
entry:
 br label %loop
loop:
 %i = phi i64 [ 0, %entry ], [ %next, %loop ]
 %a = phi i64 [ 0, %entry ], [ %total, %loop ]
 %next = add i64 %i, 1
 %total = add i64 %a, %next
 %more = icmp ult i64 %next, %n
 br i1 %more, label %loop, label %exit
exit:
 ret i64 %total
}
define i32 @scratch(i32 %value, i32 %den) {
entry:
 %slot = alloca i32
 store i32 %value, ptr %slot
 %p = getelementptr i8, ptr %slot, i64 0
 %n = load i32, ptr %p
 %q = udiv i32 %n, %den
 %live = add i32 %q, 3
 br label %next
next:
 %sum = add i32 %live, 9
 ret i32 %sum
}
"#,
    );
    let module = remelt::parser::parse(&ir).unwrap();
    let mut code = generate(&module).unwrap();
    assert!(code.contains("fn step_0_8("));
    assert!(code.contains("while fr.pc.0==2 && fr.pc.1/32==0"));
    let scratch = code.split_once("fn step_3_0(").unwrap().1;
    assert!(scratch.contains("let _t3 = gep("));
    assert!(scratch.contains("let _t4 = m.load(_t3, 32)?;"));
    assert!(scratch.contains("r[6] = _t5.wrapping_add("));
    let loop_body = code
        .split_once("fn step_2_0(")
        .unwrap()
        .1
        .split_once("fn step_3_0(")
        .unwrap()
        .0;
    assert!(!loop_body.contains("let _t"));
    for f in &module.functions {
        assert!(code.contains(&format!("fr.regs.first_chunk_mut::<{}>()", f.regs)));
    }
    for n in 1..=48 {
        let fuel = 6 * n + 2;
        let expected = remelt::interpreter::run(&module, "sum", &[n], fuel).unwrap();
        assert_eq!(expected, n * (n + 1) / 2);
        assert_eq!(
            remelt::interpreter::run(&module, "sum", &[n], fuel - 1),
            Err("out of fuel".into())
        );
    }
    assert_eq!(
        remelt::interpreter::run(&module, "outer", &[40], 264),
        Ok(42)
    );
    // Compare local load and divide traps with the interpreter at each
    // instruction budget, including the transition to the next block.
    code.push_str("fn check_scratch(){\n");
    for den in [0, 1, 7] {
        for fuel in 0..=16 {
            let expected = remelt::interpreter::run(&module, "scratch", &[91, den], fuel);
            writeln!(code, "assert_eq!(dispatch(\"scratch\",&[91,{den}],{fuel}),Result::<u64,&str>::from({expected:?}).map_err(String::from));").unwrap();
        }
    }
    code.push_str("}\n");
    code.push_str(
        r#"fn main(){
        check_scratch();
        let mut m=Machine::new(100);
        let short=Frame::new(0,0,m.mark());
        assert!(matches!(step_0_0(&mut m,&mut vec![],&mut vec![],short),Err("invalid register count")));
        for n in 1..=48 {
            let fuel = 6 * n + 2;
            assert_eq!(dispatch("sum",&[n],fuel),Ok(n*(n+1)/2));
            assert_eq!(dispatch("sum",&[n],fuel-1),Err("out of fuel".into()));
        }
        assert_eq!(run("outer",&[40],264),Ok(42));
        assert_eq!(run("outer",&[40],263),Err("out of fuel".into()));
    }"#,
    );
    build_and_run(&code, "chunked");
}

#[test]
fn writable_state_is_shared_by_calls_and_reset_between_runs() {
    let source = r#"
@counter = internal global i32 39, align 4
@seed = private constant i8 1
@bytes = private global [8 x i8] zeroinitializer
define void @increment() {
  %v = load i32, ptr @counter
  %n = add i32 %v, 1
  store i32 %n, ptr @counter
  ret void
}
define i32 @counter_value() {
  call void @increment()
  call void @increment()
  %c = load i32, ptr @counter
  %b = load i8, ptr @seed
  store i8 %b, ptr @bytes
  %r = load i8, ptr @bytes
  %x = zext i8 %r to i32
  %y = add i32 %c, %x
  ret i32 %y
}
"#;
    let m = remelt::parser::parse(source).unwrap();
    for _ in 0..2 {
        assert_eq!(
            remelt::interpreter::run(&m, "counter_value", &[], 30),
            Ok(42)
        );
    }
    let mut code = generate(&m).unwrap();
    code.push_str(
        r#"fn main(){for _ in 0..2 {
        assert_eq!(run("counter_value",&[],30),Ok(42));
        assert_eq!(run("counter_value",&[],29),Err("out of fuel".into()));
    }}"#,
    );
    build_and_run(&code, "writable");
}

#[test]
fn local_callbacks_use_exact_signature_and_checked_guest_ids() {
    let source = r#"
define i32 @plus(i32 %x) {
 %r = add i32 %x, 1
 ret i32 %r
}
define i32 @half(i32 %x) {
 %r = lshr i32 %x, 1
 ret i32 %r
}
define float @other(float %x) {
 ret float %x
}
define i32 @callback(i1 %inc, i32 %x) {
 %slot = alloca ptr
 %which = select i1 %inc, ptr @plus, ptr @half
 store ptr %which, ptr %slot
 %fp = load ptr, ptr %slot
 %r = call i32 %fp(i32 %x)
 ret i32 %r
}
define i32 @wrong(i1 %null) {
 %fp = select i1 %null, ptr null, ptr @other
 %r = call i32 %fp(i32 5)
 ret i32 %r
}
"#;
    let m = remelt::parser::parse(source).unwrap();
    for (i, answer) in [(0, 10), (1, 22)] {
        assert_eq!(
            remelt::interpreter::run(&m, "callback", &[i, 21], 8),
            Ok(answer)
        );
        assert_eq!(
            remelt::interpreter::run(&m, "wrong", &[i], 8),
            Err("invalid indirect target".into())
        );
    }
    let mut code = generate(&m).unwrap();
    code.push_str(
        r#"fn main(){
        assert_eq!(run("callback",&[0,21],8),Ok(10));
        assert_eq!(run("callback",&[1,21],8),Ok(22));
        assert_eq!(run("callback",&[1,21],7),Err("out of fuel".into()));
        for i in 0..2 {assert_eq!(run("wrong",&[i],8),Err("invalid indirect target".into()));}
    }"#,
    );
    build_and_run(&code, "callback");
}

#[test]
fn clang_callback_matches_native_bits() {
    let dir = env::temp_dir().join(format!("remelt-callback-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("callback.c"),
        r#"
static unsigned incr(unsigned n) {return n+1;}
static unsigned half(unsigned n) {return n>>1;}
unsigned apply(unsigned n,unsigned flag){
    unsigned (*op)(unsigned) = flag ? incr : half;
    return op(n);
}
"#,
    )
    .unwrap();
    fs::write(
        dir.join("driver.c"),
        r#"
#include <stdio.h>
unsigned apply(unsigned,unsigned);
int main(void) {
    unsigned x = ~0u;
    for (int i=0; i<256; i++) {
        for(unsigned f=0;f<2;f++) printf("%u %u %u\n",x,f,apply(x,f));
        x=x*1664525u+1013904223u;
    }
}
"#,
    )
    .unwrap();
    let clang = |args: &[&str]| {
        assert!(
            Command::new("clang")
                .current_dir(&dir)
                .args(args)
                .status()
                .unwrap()
                .success()
        )
    };
    clang(&["-S", "-emit-llvm", "-O0", "callback.c", "-o", "case.ll"]);
    clang(&["-fuse-ld=mold", "case.ll", "driver.c", "-o", "native"]);
    let cases = Command::new(dir.join("native")).output().unwrap();
    assert!(cases.status.success());
    let source = fs::read_to_string(dir.join("case.ll")).unwrap();
    fs::remove_dir_all(dir).unwrap();
    let module = remelt::parser::parse(&source).unwrap();
    assert!(
        module
            .functions
            .iter()
            .flat_map(|f| f.blocks.iter().flatten())
            .any(|i| matches!(i, Indirect(..)))
    );
    let mut code = generate(&module).unwrap();
    let results = String::from_utf8(cases.stdout).unwrap();
    assert_eq!(results.lines().count(), 512);
    for row in results.lines() {
        let nums: Vec<u64> = row.split_whitespace().map(|n| n.parse().unwrap()).collect();
        assert_eq!(
            remelt::interpreter::run(&module, "apply", &nums[..2], 1000),
            Ok(nums[2])
        );
    }
    code.push_str(&format!(
        r#"fn main(){{
        for row in {results:?}.lines() {{
            let nums:Vec<u64>=row.split_whitespace().map(|n|n.parse().unwrap()).collect();
            assert_eq!(run("apply",&nums[..2],1000),Ok(nums[2]));
        }}
    }}"#
    ));
    build_and_run(&code, "nativecallback");
}

#[test]
fn depth_exhaustion_precedes_invalid_indirect_target() {
    let m = remelt::parser::parse(
        r#"
define i32 @descend(i32 %n) {
  %done = icmp eq i32 %n, 0
  %fn = select i1 %done, ptr null, ptr @descend
  %next = sub i32 %n, 1
  %v = call i32 %fn(i32 %next)
  ret i32 %v
}
"#,
    )
    .unwrap();
    for (n, error) in [
        (62, "invalid indirect target"),
        (63, "call depth"),
        (64, "call depth"),
    ] {
        assert_eq!(
            remelt::interpreter::run(&m, "descend", &[n], 320),
            Err(error.into())
        );
    }
    let mut code = generate(&m).unwrap();
    code.push_str(
        r#"fn main(){
        assert_eq!(run("descend",&[62],320),Err("invalid indirect target".into()));
        assert_eq!(run("descend",&[63],320),Err("call depth".into()));
        assert_eq!(run("descend",&[64],320),Err("call depth".into()));
    }"#,
    );
    build_and_run(&code, "callback-depth");
}

#[test]
fn instances_persist_heap_and_globals_and_close_on_failure() {
    let m = remelt::parser::parse(
        r#"
@c = internal global i8 18
declare ptr @malloc(i64)
declare void @free(ptr)
define ptr @make() {
  %p = call ptr @malloc(i64 1)
  %x = load i8, ptr @c
  store i8 %x, ptr %p
  %n = add i8 %x, 1
  store i8 %n, ptr @c
  ret ptr %p
}
define i8 @consume(ptr %p) {
  %x = load i8, ptr %p
  call void @free(ptr %p)
  ret i8 %x
}
"#,
    )
    .unwrap();
    let checks = r#"
let p = a.run("make",&[],100).unwrap();
let q = a.run("make",&[],100).unwrap();
assert_ne!(p,q);
assert_eq!(a.run("consume",&[p],100),Ok(18));
assert_eq!(a.run("consume",&[q],100),Ok(19));
assert!(a.run("consume",&[p],100).is_err());
assert_eq!(a.run("make",&[],100),Err("instance closed".into()));
let r = b.run("make",&[],100).unwrap();
assert_eq!(b.run("consume",&[r],100),Ok(18));
assert!(b.run("make",&[],0).is_err());
assert_eq!(b.run("make",&[],100),Err("instance closed".into()));
"#;
    let mut a = remelt::interpreter::Instance::new(&m);
    let p = a.run("make", &[], 100).unwrap();
    let q = a.run("make", &[], 100).unwrap();
    assert_ne!(p, q);
    assert_eq!(a.run("consume", &[p], 100), Ok(18));
    assert_eq!(a.run("consume", &[q], 100), Ok(19));
    assert!(a.run("consume", &[p], 100).is_err());
    assert_eq!(a.run("make", &[], 100), Err("instance closed".into()));
    let mut code = generate(&m).unwrap();
    code.push_str("fn main(){let mut a=Instance::new(); let mut b=Instance::new();");
    code.push_str(checks);
    code.push('}');
    build_and_run(&code, "instances");
}

#[test]
fn borrowed_reads_match_machine_including_errors_and_transfer_charges() {
    let mut ir = String::new();
    for width in [1, 8, 16, 32, 64] {
        ir.push_str(&format!(
            "define i{width} @read{width}(ptr %buf, i64 %offset) {{\n  %p = getelementptr i8, ptr %buf, i64 %offset\n  %v = load i{width}, ptr %p, align 1\n  ret i{width} %v\n}}\n"
        ));
    }
    ir.push_str(
        r#"
define i8 @alias(ptr %buf, ptr %other) {
  %v = load i8, ptr %other
  ret i8 %v
}
define i8 @update(ptr %buf, i8 %x) {
  %v = load i8, ptr %buf
  store i8 %x, ptr %buf
  ret i8 %v
}
define i8 @middle(i8 %k, ptr %buf, i64 %offset) {
  %p = getelementptr i8, ptr %buf, i64 %offset
  %v = load i8, ptr %p
  %sum = add i8 %v, %k
  ret i8 %sum
}
"#,
    );
    let mut code = generate(&remelt::parser::parse(&ir).unwrap()).unwrap();
    assert!(code.contains("fn view_load("));
    code.push_str(
        r#"
fn main(){
    let input = [0x13,0xc7,0x20,0xfa,0x8e,0x0,0x2e,0xd5,0x9a];
    assert_eq!(BUFFER_NAME_0,"read1");
    assert_eq!(BUFFER_NAME_4,"read64");
    assert_eq!(BUFFER_NAME_5,"alias");
    let mut data = input;
    let mut check = |name:&str, args:&[u64], fuel:u64| {
        let direct=direct_buffer(name,&data,args,fuel).expect("direct view");
        if let Ok(one) = <&[u64;1]>::try_from(args) {
            let fixed=match name {
                "read1"=>buffer_0(&data,one,fuel),
                "read8"=>buffer_1(&data,one,fuel),
                "read16"=>buffer_2(&data,one,fuel),
                "read32"=>buffer_3(&data,one,fuel),
                "read64"=>buffer_4(&data,one,fuel),
                "alias"=>buffer_5(&data,one,fuel),
                _=>unreachable!(),
            };
            assert_eq!(fixed,direct);
        }
        let general=with_buffer(&mut data,args,fuel,|m,all| execute(name,all,m));
        assert_eq!(direct,general,"{name} {args:?} {fuel}");
        assert_eq!(run_with_buffer(name,&mut data,args,fuel),general.map_err(String::from));
        assert_eq!(data,input);
    };
    for width in [1,8,16,32,64] {
        let name=format!("read{width}");
        for offset in [0,1,2,5,8,9,u64::MAX,1<<32, u64::from(u32::MAX)] {
            for fuel in 0..=22 {
                check(&name,&[offset],fuel);
            }
        }
    }
    for ptr in [0,1,1<<32,(1<<32)+8,(1<<32)+9,2<<32,1<<63,u64::MAX] {
        check("alias",&[ptr],50);
    }
    check("alias",&[],0);
    check("alias",&[],100);
    check("alias",&vec![0;65536],0);
    fn positioned<const POS:usize>(data:&mut [u8],args:&[u64],fuel:u64) {
        let direct=direct_positioned::<POS>("middle",data,args,fuel).expect("positioned view");
        if let Ok(pair) = <&[u64;2]>::try_from(args) {
            assert_eq!(BUFFER_NAME_7,"middle");
            assert_eq!(buffer_at_7::<POS>(data,pair,fuel),direct);
        }
        let general=with_buffer(data,args,fuel,|m,all|{
            position_buffer(all,POS)?;
            execute("middle",all,m)
        });
        assert_eq!(direct,general,"{POS} {args:?} {fuel}");
        assert_eq!(run_with_buffer_at::<POS>("middle",data,args,fuel),general.map_err(String::from));
    }
    for fuel in 0..=24 {
        for offset in [0,8,9,u64::MAX] {
            positioned::<1>(&mut data,&[0x1ff,offset],fuel);
        }
        positioned::<1>(&mut data,&[],fuel);
        positioned::<2>(&mut data,&[0,1<<32],fuel);
        positioned::<3>(&mut data,&[0,0],fuel);
    }
    positioned::<1>(&mut data,&vec![0;65536],0);
    assert_eq!(data,input);
    assert_eq!(run_with_buffer("read1",&mut [],&[0],3),Err("out of bounds".into()));
    assert!(direct_buffer("update",&data,&[27],50).is_none());
    assert_eq!(run_with_buffer("update",&mut data,&[27],20),Err("out of fuel".into()));
    assert_eq!(data,input);
    assert_eq!(run_with_buffer("update",&mut data,&[27],21),Ok(0x13));
    assert_eq!(data[0],27);
}
"#,
    );
    build_and_run(&code, "borrowed");
}

#[test]
fn promotion_preserves_the_next_session_allocation() {
    let mut m = remelt::parser::parse(
        r#"
declare ptr @malloc(i64)
define i8 @private_slot(i8 %v) {
  %p = alloca i8
  store i8 %v, ptr %p
  %x = load i8, ptr %p
  ret i8 %x
}
define ptr @new_object() {
  %p = call ptr @malloc(i64 1)
  ret ptr %p
}
"#,
    )
    .unwrap();
    for optimized in [false, true] {
        if optimized {
            assert_eq!(remelt::opt::promote(&mut m), 2);
        }
        let mut instance = remelt::interpreter::Instance::new(&m);
        for index in 1..=8 {
            assert_eq!(instance.run("private_slot", &[index], 4), Ok(index));
            assert_eq!(instance.run("new_object", &[], 3), Ok((index * 2) << 32));
        }
    }
    let mut code = generate(&m).unwrap();
    code.push_str(
        r#"fn main() {
        let mut instance=Instance::new();
        for index in 1..=8 {
            assert_eq!(instance.run("private_slot",&[index],4),Ok(index));
            assert_eq!(instance.run("new_object",&[],3),Ok((index*2)<<32));
        }
    }"#,
    );
    build_and_run(&code, "stable_session_tokens");
}

#[test]
fn split_dispatch_unwinds_to_the_saved_group_at_the_depth_boundary() {
    use std::fmt::Write;
    let mut ir = String::from(
        r#"
@_ZTIi = external constant ptr
declare i32 @__gxx_personality_v0(...)
declare ptr @__cxa_allocate_exception(i64)
declare void @__cxa_throw(ptr, ptr, ptr)
declare ptr @__cxa_begin_catch(ptr)
declare void @__cxa_end_catch()

define i32 @outer(i8 %depth) personality ptr @__gxx_personality_v0 {
entry:
  %result = invoke i32 @descend(i8 %depth) to label %b0 unwind label %caught
b0:
  %normal = phi i32 [ %result, %entry ]
"#,
    );
    for i in 1..=256 {
        writeln!(ir, "  br label %b{i}\nb{i}:").unwrap();
    }
    ir.push_str(
        r#"
  ret i32 %normal
caught:
  %pad = landingpad { ptr, i32 } catch ptr null
  %obj = extractvalue { ptr, i32 } %pad, 0
  %p = call ptr @__cxa_begin_catch(ptr %obj)
  %value = load i32, ptr %p
  call void @__cxa_end_catch()
  ret i32 %value
}

define i32 @descend(i8 %n) {
entry:
  %slot = alloca i8
  store i8 %n, ptr %slot
  %skip = icmp eq i8 %n, 255
  br i1 %skip, label %ok, label %test
ok:
  ret i32 7
test:
  %last = icmp eq i8 %n, 0
  br i1 %last, label %throw, label %next
next:
  %less = sub i8 %n, 1
  %answer = call i32 @descend(i8 %less)
  ret i32 %answer
throw:
  %exception = call ptr @__cxa_allocate_exception(i64 4)
  store i32 42, ptr %exception
  call void @__cxa_throw(ptr %exception, ptr @_ZTIi, ptr null)
  unreachable
}
"#,
    );
    let m = remelt::parser::parse(&ir).unwrap();
    let mut code = generate(&m).unwrap();
    assert!(code.contains("fn step_0_8("));
    code.push_str("fn main() { let mut instance = Instance::new();\n");
    for (depth, expected) in [
        (255, Ok(7)),
        (0, Ok(42)),
        (62, Ok(42)),
        (255, Ok(7)),
        (63, Err("call depth".to_string())),
    ] {
        let actual = remelt::interpreter::run(&m, "outer", &[depth], 10000);
        assert_eq!(actual, expected);
        writeln!(code,"assert_eq!(instance.run(\"outer\",&[{depth}],10000).as_ref().map_err(String::as_str).copied(),{expected:?});").unwrap();
    }
    code.push('}');
    build_and_run(&code, "unwind-groups");
}

#[test]
fn local_dispatch_loops_keep_both_entries_and_charges() {
    use std::fmt::Write;
    let mut ir = String::from(
        r#"
define i8 @paired(i1 %enter_tail, i8 %limit) {
entry:
  br i1 %enter_tail, label %tail, label %head
head:
  %h = phi i8 [ 0, %entry ], [ %next, %tail ]
  %stop = icmp eq i8 %h, %limit
  br i1 %stop, label %exit, label %tail
tail:
  %t = phi i8 [ 9, %entry ], [ %h, %head ]
  %next = add i8 %t, 1
  %last = icmp eq i8 %next, 16
  br i1 %last, label %exit, label %head
exit:
  %result = phi i8 [ %h, %head ], [ %next, %tail ]
  ret i8 %result
}

define i8 @alone(i8 %limit) {
entry:
  br label %body
body:
  %i = phi i8 [ 0, %entry ], [ %next, %body ]
  %next = add i8 %i, 1
  %done = icmp eq i8 %next, %limit
  br i1 %done, label %exit, label %body
exit:
  ret i8 %next
}

define i8 @resumed(i8 %limit) {
entry:
  br label %body
body:
  %i = phi i8 [ 0, %entry ], [ %next, %body ]
  %next = call i8 @plus_one(i8 %i)
  %done = icmp eq i8 %next, %limit
  br i1 %done, label %exit, label %body
exit:
  ret i8 %next
}

define i8 @plus_one(i8 %x) {
  %value = add i8 %x, 1
  ret i8 %value
}
define i8 @seam(i1 %exit) {
entry:
"#,
    );
    // A cycle spanning groups 0 and 1 must continue through the dispatcher.
    for i in 1..=31 {
        writeln!(ir, " br label %b{i}\nb{i}:").unwrap();
    }
    ir.push_str(" br label %b32\nb32:\n br i1 %exit, label %b33, label %b31\nb33:\n");
    for i in 34..=256 {
        writeln!(ir, " br label %b{i}\nb{i}:").unwrap();
    }
    ir.push_str(" ret i8 73\n}\n");
    ir.push_str(
        r#"
define i8 @exchange(i8 %limit, i8 %den) {
entry:
  %p = alloca i8
  store i8 9, ptr %p
  br label %head
head:
  %i = phi i8 [ 0, %entry ], [ %next, %tail ]
  %x = phi i8 [ 11, %entry ], [ %y, %tail ]
  %y = phi i8 [ 27, %entry ], [ %x, %tail ]
  %stop = icmp eq i8 %i, %limit
  br i1 %stop, label %exit, label %tail
tail:
  %next = add i8 %i, 1
  %quot = udiv i8 %x, %den
  store i8 %quot, ptr %p
  %done = icmp eq i8 %next, 4
  br i1 %done, label %exit, label %head
exit:
  %v = load i8, ptr %p
  %diff = sub i8 %x, %y
  %out = add i8 %diff, %v
  ret i8 %out
}
define i8 @either(i1 %skip, i8 %n) {
entry:
  br i1 %skip, label %tail, label %head
head:
  %v = phi i8 [ 7, %entry ], [ %next, %tail ]
  %stop = icmp eq i8 %v, 8
  br i1 %stop, label %exit, label %tail
tail:
  %next = add i8 %n, 1
  %done = icmp eq i8 %n, 9
  br i1 %done, label %exit, label %head
exit:
  %result = phi i8 [ %v, %head ], [ %next, %tail ]
  ret i8 %result
}
"#,
    );
    ir.push_str(
        r#"
define i8 @chain(i1 %skip, i1 %exit) {
entry:
  br i1 %skip, label %join, label %first
first:
  %v = add i8 6, 2
  br i1 %exit, label %done, label %second
second:
  %w = add i8 %v, 1
  br label %join
join:
  %joined = phi i8 [ 5, %entry ], [ %w, %second ]
  br label %done
done:
  %result = phi i8 [ %joined, %join ], [ %v, %first ]
  ret i8 %result
}
define i8 @changing(ptr %fixed, ptr %initial, ptr %other, i1 %skip) {
entry:
  br label %head
head:
  %rolling = phi ptr [ %initial, %entry ], [ %other, %tail ]
  %again = phi i1 [ true, %entry ], [ false, %tail ]
  br i1 %skip, label %unused, label %tail
tail:
  %probe = getelementptr i8, ptr %fixed, i64 0
  %byte = load i8, ptr %probe
  %current = load i8, ptr %rolling
  %sum = add i8 %byte, %current
  br i1 %again, label %head, label %exit
exit:
  ret i8 %sum
unused:
  ret i8 0
}
define i64 @hinted(ptr %base, i64 %offset, i64 %limit) {
entry:
  %origin = getelementptr i8, ptr %base, i64 %offset
  br label %head
head:
  %i = phi i64 [ 1, %entry ], [ %next, %tail ]
  %done = icmp uge i64 %i, %limit
  br i1 %done, label %exit, label %tail
tail:
  %addr = getelementptr i8, ptr %origin, i64 %i
  %old = load i16, ptr %addr, align 1
  %low = load i8, ptr %addr
  %ext = zext i8 %low to i16
  %new = add i16 %old, %ext
  store i16 %new, ptr %addr, align 1
  %next = add i64 %i, 1
  %stop = icmp eq i64 %next, 9
  br i1 %stop, label %exit, label %head
exit:
  ret i64 %i
}
"#,
    );
    let m = remelt::parser::parse(&ir).unwrap();
    let mut code = generate(&m).unwrap();
    assert!(code.contains("(0,1|2,0) => loop"));
    assert!(code.contains("(1,1,0) => loop"));
    assert!(!code.contains("(2,1,0) => loop"));
    assert!(!code.contains("(4,31|32,0)"));
    assert!(code.contains("(4,28,0) => {"));
    assert!(!code.contains("(4,29,0) => {"));
    assert!(code.contains("(4,32,0) => {"));
    assert!(!code.contains("(7,1,0) => {"));
    assert!(!code.contains("(7,2,0) => {"));
    assert!(code.contains("(7,3,0) => {"));
    assert!(code.contains("if fr.pc.1 != 2 { continue; }"));
    for id in [5, 6] {
        let marker = format!("({id},1|2,0) => {{\nlet mut _l");
        let pair = code
            .split_once(&marker)
            .unwrap()
            .1
            .split_once("\n},\n")
            .unwrap()
            .0;
        assert!(pair.contains("loop { if fr.pc.1 == 1 {"));
        assert!(pair.contains("]=_l"));
    }
    assert_eq!(code.matches(".ok().map(|x|x.0);").count(), 2);
    assert_eq!(code.matches("loop_load::<").count(), 4);
    assert_eq!(code.matches(".filter(|_| _l").count(), 1);
    // A GEP that overwrites the invariant base cannot use its old slot.
    let mut changed = m.clone();
    let body = &mut changed.functions.last_mut().unwrap().blocks[2];
    let Gep(_, Reg(base), ..) = body[0] else {
        panic!("expected GEP")
    };
    body.insert(0, Gep(base, Reg(0), 1, 64, Imm(0)));
    assert_eq!(
        generate(&changed).unwrap().matches("loop_load::<").count(),
        2
    );
    let trap = remelt::interpreter::run(&m, "exchange", &[2, 0], 100).unwrap_err();
    writeln!(
        code,
        r#"fn check_trap() {{ assert_eq!(run("exchange", &[2,0],100),Err({trap:?}.into())); }}"#
    )
    .unwrap();
    code.push_str(
        r#"fn main() {
        check_trap();
        assert_eq!(run("seam",&[1],257),Ok(73));
        assert_eq!(run("seam",&[0],257),Err("out of fuel".into()));
    "#,
    );
    // Both entry arms and exits must preserve the predecessor and
    // charge exactly the blocks visited, including a partially funded lap.
    for (name, args) in [
        ("paired", &[0, 0][..]),
        ("chain", &[0, 0]),
        ("chain", &[0, 1]),
        ("chain", &[1, 0]),
        ("chain", &[1, 1]),
        ("paired", &[0, 4]),
        ("paired", &[1, 10]),
        ("paired", &[1, 3]),
        ("alone", &[4]),
        ("resumed", &[4]),
        ("exchange", &[0, 0]),
        ("exchange", &[1, 1]),
        ("exchange", &[2, 2]),
        ("exchange", &[3, 1]),
        ("exchange", &[9, 3]),
        ("either", &[0, 7]),
        ("either", &[1, 7]),
        ("either", &[0, 9]),
        ("either", &[1, 9]),
    ] {
        let cost = (0..=100)
            .find(|&fuel| remelt::interpreter::run(&m, name, args, fuel).is_ok())
            .unwrap();
        let expected = remelt::interpreter::run(&m, name, args, cost).unwrap();
        writeln!(
            code,
            r#"for fuel in 0..={cost} {{
            let expected=if fuel<{cost} {{Err("out of fuel".to_string())}} else {{Ok({expected})}};
            assert_eq!(run("{name}",&{args:?},fuel),expected);
        }}"#
        )
        .unwrap();
    }
    for args in [
        [0, 1],
        [0, 5],
        [0, 9],
        [u64::MAX, 5],
        [6, 4],
        [i32::MAX as u64, 3],
    ] {
        for fuel in [20, 48, 200] {
            let mut data = [7u8; 8];
            let expected =
                remelt::interpreter::run_with_buffer(&m, "hinted", &mut data, &args, fuel);
            writeln!(
                code,
                r#"{{
let mut bytes=[7u8;8];
let result=run_with_buffer("hinted",&mut bytes,&{args:?},{fuel});
assert_eq!(result,Result::<u64,&str>::from({expected:?}).map_err(String::from));
assert_eq!(bytes,{data:?});
}}"#
            )
            .unwrap();
        }
    }
    code.push_str(
        r#"
let mut m=Machine::new(500);
assert_eq!(execute("hinted",&[0,0,1],&mut m),Ok(1));
assert_eq!(execute("hinted",&[0,0,2],&mut m),Err("invalid allocation"));
let base=m.alloc(8).unwrap();
assert_eq!(execute("hinted",&[base,0,2],&mut m),Err("uninitialized byte"));
m.install_global(&[1,2,3,4]).unwrap();
let ro=0x8000_0000u64<<32;
assert_eq!(execute("hinted",&[ro,0,1],&mut m),Ok(1));
assert_eq!(execute("hinted",&[ro,0,2],&mut m),Err("read-only global"));
let a=m.alloc_buffer(&[8,9]).unwrap();
let b=m.alloc_buffer(&[12]).unwrap();
assert_eq!(execute("changing",&[a,a+1,b,0],&mut m),Ok(20));
assert_eq!(execute("changing",&[a,b,a+1,0],&mut m),Ok(17));
assert_eq!(execute("changing",&[a,a,ro,0],&mut m),Ok(9));
assert_eq!(execute("changing",&[ro,a,a,0],&mut m),Ok(9));
assert_eq!(execute("changing",&[a,a,a+2,0],&mut m),Err("out of bounds"));
assert_eq!(execute("changing",&[a,a,base,0],&mut m),Err("uninitialized byte"));
assert_eq!(execute("changing",&[a,a,0,0],&mut m),Err("invalid allocation"));
assert_eq!(execute("changing",&[0,0,0,1],&mut m),Ok(0));
"#,
    );
    code.push('}');
    build_and_run(&code, "local-dispatch");
}

#[test]
fn ordered_float_reductions_avoid_generic_dispatch() {
    let module = remelt::parser::parse(
        r#"
define float @sum(float %seed) {
  %v = call float @llvm.vector.reduce.fadd.v3f32(float %seed, <3 x float> <float 1.0, float -16777216.0, float 1.0>)
  ret float %v
}
define double @product(double %seed) {
  %v = call double @llvm.vector.reduce.fmul.v2f64(double %seed, <2 x double> <double -3.0, double 0.5>)
  ret double %v
}
define double @remainder(double %x, double %y) {
  %a = fsub double %x, %y
  %b = fdiv double %a, %y
  %c = frem double %b, %y
  ret double %c
}
"#,
    )
    .unwrap();
    let mut code = generate(&module).unwrap();
    assert!(!code.contains("fn bin("));
    assert!(!code.contains("float_op("));
    code.push_str(
        r#"
fn main() {
    let seed = u64::from(16777216f32.to_bits());
    assert_eq!(entry_0(&[seed],4),Ok(u64::from(1f32.to_bits())));
    assert_eq!(entry_0(&[seed],3),Err("out of fuel"));
    for x in [0.0f64,-0.0,1.25,f64::INFINITY,f64::from_bits(1)] {
        assert_eq!(entry_1(&[x.to_bits()],3),Ok((x * -3.0 * 0.5).to_bits()));
    }
    assert_eq!(entry_2(&[9f64.to_bits(),2f64.to_bits()],4),Ok(1.5f64.to_bits()));
    assert!(f64::from_bits(entry_2(&[1f64.to_bits(),0],4).unwrap()).is_nan());
}
"#,
    );
    build_and_run(&code, "ordered-floats");
}

#[test]
fn generated_float_predicates_match_interpreter_without_dispatch() {
    use remelt::{interpreter, parser};
    use std::fmt::Write;
    let predicates = [
        "false", "true", "ord", "uno", "oeq", "one", "olt", "ole", "ogt", "oge", "ueq", "une",
        "ult", "ule", "ugt", "uge",
    ];
    let mut ir = String::new();
    for ty in ["float", "double"] {
        for pred in predicates {
            writeln!(ir, "define i1 @{ty}_{pred}({ty} %x, {ty} %y) {{\n  %v = fcmp {pred} {ty} %x, %y\n  ret i1 %v\n}}").unwrap();
        }
        writeln!(
            ir,
            "define {ty} @{ty}_neg({ty} %x) {{\n  %v = fneg {ty} %x\n  ret {ty} %v\n}}"
        )
        .unwrap();
    }
    let module = parser::parse(&ir).unwrap();
    let mut code = generate(&module).unwrap();
    assert!(!code.contains("fn cmp("));
    assert!(!code.contains("fn unary("));
    code.push_str("fn main(){\n");
    for ty in ["float", "double"] {
        let bits = |x: f64| {
            if ty == "float" {
                u64::from((x as f32).to_bits())
            } else {
                x.to_bits()
            }
        };
        let nan = if ty == "float" {
            0x7f80_1234u64
        } else {
            0xfff0_0000_0000_1234
        };
        let values = [
            bits(0.0),
            bits(-0.0),
            bits(-1.0),
            bits(1.0),
            bits(f64::INFINITY),
            bits(f64::NEG_INFINITY),
            1,
            nan,
            bits(f64::NAN),
        ];
        writeln!(code, "{{let values: [u64;9] = {values:?};").unwrap();
        let neg = format!("{ty}_neg");
        let expected = values.map(|x| interpreter::run(&module, &neg, &[x], 2).unwrap());
        writeln!(code,"for (x,v) in values.into_iter().zip({expected:?}) {{assert_eq!(run({neg:?},&[x],2),Ok(v));}}").unwrap();
        for pred in predicates {
            let name = format!("{ty}_{pred}");
            let mut expected = Vec::new();
            for x in values {
                for y in values {
                    expected.push(interpreter::run(&module, &name, &[x, y], 2).unwrap());
                }
            }
            writeln!(code,"{{let mut expected={expected:?}.into_iter(); for x in values {{for y in values {{assert_eq!(run({name:?},&[x,y],2), Ok(expected.next().unwrap()));}}}} assert!(run({name:?},&[0,0],1).is_err());}}").unwrap();
        }
        code.push_str("}\n");
    }
    code.push('}');
    build_and_run(&code, "float-predicates");
}

#[test]
fn bit_intrinsics_use_lane_width_without_dispatch() {
    use remelt::{interpreter, parser};
    use std::fmt::Write;
    let mut ir = String::new();
    let mut names = Vec::new();
    for w in [1, 2, 7, 8, 9, 15, 16, 24, 31, 32, 33, 48, 63, 64] {
        for op in ["ctpop", "ctlz", "cttz", "bitreverse", "bswap"] {
            if op == "bswap" && w % 16 != 0 {
                continue;
            }
            let name = format!("{op}_{w}");
            let flag = if matches!(op, "ctlz" | "cttz") {
                ", i1 false"
            } else {
                ""
            };
            writeln!(ir, "define i{w} @{name}(i{w} %x) {{\n  %r = call i{w} @llvm.{op}.i{w}(i{w} %x{flag})\n  ret i{w} %r\n}}").unwrap();
            names.push(name);
        }
    }
    let module = parser::parse(&ir).unwrap();
    let mut code = generate(&module).unwrap();
    assert!(!code.contains("fn unary("));
    code.push_str("fn main(){\n");
    let inputs = [0, 1, 2, 128, 1 << 63, 0x0102_0304_0506_0708, u64::MAX];
    writeln!(code, "let inputs: [u64;7] = {inputs:?};").unwrap();
    for name in names {
        let expected = inputs.map(|x| interpreter::run(&module, &name, &[x], 2).unwrap());
        writeln!(code, "for (x,v) in inputs.into_iter().zip({expected:?}) {{assert_eq!(run({name:?},&[x],2),Ok(v));}} assert!(run({name:?},&[0],1).is_err());").unwrap();
    }
    code.push('}');
    build_and_run(&code, "bit-lanes");
}

#[test]
fn saturating_and_minmax_entries_use_exact_lane_limits() {
    use std::fmt::Write;
    let mut ir = String::new();
    for w in [1, 7, 8, 13, 24, 32, 48, 63, 64] {
        for op in [
            "uadd.sat", "usub.sat", "sadd.sat", "ssub.sat", "umin", "umax", "smin", "smax",
        ] {
            writeln!(ir, "define i{w} @{op}_{w}(i{w} %x, i{w} %y) {{\n  %r = call i{w} @llvm.{op}.i{w}(i{w} %x, i{w} %y)\n  ret i{w} %r\n}}").unwrap();
        }
    }
    let mut code = generate(&remelt::parser::parse(&ir).unwrap()).unwrap();
    assert!(!code.contains("fn bin("));
    code.push_str(r#"
fn main() {
    for w in [1, 7, 8, 13, 24, 32, 48, 63, 64] {
        let sign = 1i128 << (w - 1);
        let max = sign * 2 - 1;
        let signed_word = |v:i128| (v ^ sign) - sign;
        let cases = [0, 1, sign-1, sign, max-1, max, u64::MAX as i128];
        for x in cases {
            for y in cases {
                let args = [x as u64, y as u64];
                let (a,b) = (x & max, y & max);
                let (i,j) = (signed_word(a), signed_word(b));
                for (op, expected, cost) in [
                    ("uadd.sat",(a+b).min(max),2), ("usub.sat",(a-b).max(0),2),
                    ("sadd.sat",(i+j).clamp(-sign,sign-1),9), ("ssub.sat",(i-j).clamp(-sign,sign-1),9),
                    ("umin",a.min(b),2), ("umax",a.max(b),2), ("smin",i.min(j),2), ("smax",i.max(j),2)
                ] {
                    let name = format!("{op}_{w}");
                    assert_eq!(run(&name,&args,cost),Ok((expected & max) as u64),"{name} {args:?}");
                    assert!(run(&name,&args,cost-1).is_err());
                }
            }
        }
    }
}
"#);
    build_and_run(&code, "saturating-lanes");
}

#[test]
fn borrowed_early_exits_charge_only_executed_blocks() {
    let ir = r#"
define i64 @scan(ptr %a, ptr %b, i64 %len) {
entry:
 br label %read
read:
 %p = phi ptr [ %a, %entry ], [ %pp, %advance ]
 %q = phi ptr [ %b, %entry ], [ %qq, %advance ]
 %left = phi i64 [ %len, %entry ], [ %next, %advance ]
 %x = load i8, ptr %p
 %y = load i8, ptr %q
 %stop = icmp ugt i8 %x, %y
 br i1 %stop, label %exit, label %advance
advance:
 %pp = getelementptr i8, ptr %p, i64 1
 %qq = getelementptr i8, ptr %q, i64 1
 %next = sub i64 %left, 1
 %more = icmp ne i64 %next, 0
 br i1 %more, label %read, label %exit
exit:
 %r = phi i64 [ %left, %read ], [ %next, %advance ]
 ret i64 %r
}

define i64 @flag(ptr %a, i64 %len) {
entry:
 br label %read
read:
 %p = phi ptr [ %a, %entry ], [ %pp, %advance ]
 %left = phi i64 [ %len, %entry ], [ %next, %advance ]
 %x = load i8, ptr %p
 %bits = and i8 %x, 8
 %go = icmp eq i8 %bits, 0
 br i1 %go, label %advance, label %exit
advance:
 %pp = getelementptr i8, ptr %p, i64 1
 %next = add i64 %left, -1
 %done = icmp eq i64 %next, 0
 br i1 %done, label %exit, label %read
exit:
 %r = phi i64 [ %left, %read ], [ %next, %advance ]
 ret i64 %r
}
"#;
    let mut code = generate(&remelt::parser::parse(ir).unwrap()).unwrap();
    assert!(code.contains(".zip(s1)"));
    assert_eq!(code.matches("let mut skip=0u64;").count(), 2);
    for view in code
        .split("fn view")
        .filter(|s| s.contains("let mut skip=0u64;"))
    {
        assert!(view.find("let mut skip=0u64;").unwrap() < view.find("if pc==1{").unwrap());
    }
    for other in [
        ir.replace("sub i64 %left, 1", "sub i64 %left, 2"),
        ir.replace("ptr %q, i64 1", "ptr %q, i64 2"),
        ir.replace("[ %qq, %advance ]", "[ %pp, %advance ]"),
        ir.replace(
            "icmp ugt i8 %x, %y",
            "icmp ugt i8 %x, %y\n %t = udiv i8 %x, %y",
        ),
    ] {
        let module = remelt::parser::parse(&other).unwrap();
        assert!(!generate(&module).unwrap().contains(".zip(s1)"));
    }
    code.push_str(
        r#"
fn main(){
    for stop in 0..=4 {
        let mut bytes=[7u8;8];
        if stop<4 {bytes[stop]=9;}
        for p in [1<<32,(1<<32)+1,(1<<32)+4,(1<<32)+6,2<<32,0] {
            for n in [0,1,3,4,5,u64::MAX] {
                for fuel in 0..=92 {
                    let args=[p,n];
                    let direct=direct_buffer("scan",&bytes,&args,fuel).unwrap();
                    let general=with_buffer(&mut bytes,&args,fuel,|m,all|execute("scan",all,m));
                    assert_eq!(direct,general,"{stop} {p} {n} {fuel}");
                }
            }
        }
    }
    // Nonzero offsets, equal pointers, partially overlapping spans,
    // and invalid suffixes that must remain unobserved on early exit.
    for (a,b) in [(1,1),(1,2),(2,1),(5,117),(117,5)] {
        for n in [0,1,16,17,63,64,65,80,97,112] {
            for flip in [0,1,15,16,17,31,32,33,47,63,96] {
                let mut data=[7u8;214];
                data[flip]=9;
                let args=[RegionArg::Offset(a),RegionArg::Offset(b),RegionArg::Scalar(n)];
                for fuel in [213,214,215,406,407,598,599,2000] {
                    let direct=run_with_region("scan",&mut data,&args,fuel);
                    let general=with_buffer(&mut data,&[],fuel,|m,all| {
                        region_words(&args,all[0],214,|words|execute("scan",words,m))
                    });
                    assert_eq!(direct,general.map_err(String::from),"{a} {b} {n} {flip} {fuel}");
                }
            }
        }
    }
    for stop in [0,1,15,16,17,31,32,33,47,48,49,64,65,80] {
        let mut bytes=[7u8;160];
        if stop<80 {bytes[stop]=9;}
        for n in [16u64,17,32,63,64,65,79,80,81] {
            for fuel in [320,321,480,481,640,641,2000] {
                let direct=direct_buffer("flag",&bytes,&[n],fuel).unwrap();
                let general=with_buffer(&mut bytes,&[n],fuel,|m,all|execute("flag",all,m));
                assert_eq!(direct,general,"flag {stop} {n} {fuel}");
            }
            for base in [(1<<32)+80,(1<<32)+82] {
                let exact=320+1+12*n+2;
                for fuel in [160,161,352,353,544,545,736,737,exact-1,exact,2000] {
                    let args=[base,n];
                    let direct=direct_buffer("scan",&bytes,&args,fuel).unwrap();
                    let general=with_buffer(&mut bytes,&args,fuel,|m,all|execute("scan",all,m));
                    assert_eq!(direct,general,"{stop} {base} {n} {fuel}");
                }
            }
        }
    }
}
"#,
    );
    build_and_run(&code, "early-exit");
}

#[test]
fn borrowed_byte_windows_check_the_highest_access_and_keep_trap_order() {
    let ir = r#"
define i8 @sparse(ptr %unused, ptr %p) {
 %a = load i8, ptr %p
 %q = getelementptr i8, ptr %p, i64 7
 %b = load i8, ptr %q
 %x = xor i8 %a, %b
 %r = getelementptr i8, ptr %p, i64 2
 %c = load i8, ptr %r
 %y = add i8 %x, %c
 ret i8 %y
}
define i8 @trap(ptr %unused, ptr %p) {
 %a = load i8, ptr %p
 %b = udiv i8 10, %a
 %q = getelementptr i8, ptr %p, i64 7
 %c = load i8, ptr %q
 %y = add i8 %b, %c
 ret i8 %y
}
"#;
    let mut module = remelt::parser::parse(ir).unwrap();
    module.functions[0].regs = 513;
    assert!(!generate(&module).unwrap().contains("fn view0("));
    module.functions[0].regs = 512;
    let mut code = generate(&module).unwrap();
    assert_eq!(code.matches("let window=view_window::<8>").count(), 1);
    code.push_str(
        r#"
fn main(){
    let mut bytes = [9,11,14,2,5,3,6,7,0];
    for name in ["sparse","trap"] {
        for base in [0,1<<32,(1<<32)+1,(1<<32)+2,(1<<32)+8,
                     (1<<32)+0x7fff_ffff,(1<<33)-1,1<<33,u64::MAX] {
            for fuel in 0..=30 {
                let direct=direct_buffer(name,&bytes,&[base],fuel).unwrap();
                let general=with_buffer(&mut bytes,&[base],fuel,|m,all| execute(name,all,m));
                assert_eq!(direct,general,"{name} {base} {fuel}");
            }
        }
    }
    assert_eq!(direct_buffer("trap",&bytes,&[(1<<32)+8],30), Some(Err("division by zero")));
}
"#,
    );
    build_and_run(&code, "window");
}

#[test]
fn borrowed_streams_match_every_checked_step() {
    let mut ir = String::new();
    for width in [8, 16, 32, 64] {
        ir.push_str(&format!(
            r#"
define i{width} @stream{width}(ptr %unused, ptr %base, i64 %start, i64 %end) {{
entry:
 br label %loop
loop:
 %i = phi i64 [ %start, %entry ], [ %next, %loop ]
 %a = phi i{width} [ 37, %entry ], [ %sum, %loop ]
 %p = getelementptr i{width}, ptr %base, i64 %i
 %x = load i{width}, ptr %p, align 1
 %sum = xor i{width} %a, %x
 %next = add i64 %i, 1
 %done = icmp eq i64 %next, %end
 br i1 %done, label %exit, label %loop
exit:
 %result = add i{width} %sum, %a
 ret i{width} %result
}}
"#
        ));
    }
    let paired = r#"
define i32 @paired(ptr %unused, ptr %left, ptr %right, i64 %start, i64 %end) {
entry:
 br label %loop
loop:
 %i = phi i64 [ %start, %entry ], [ %next, %loop ]
 %a = phi i32 [ 37, %entry ], [ %sum, %loop ]
 %p = getelementptr i8, ptr %left, i64 %i
 %x = load i8, ptr %p, align 1
 %u = zext i8 %x to i32
 %q = getelementptr i16, ptr %right, i64 %i
 %y = load i16, ptr %q, align 1
 %v = zext i16 %y to i32
 %product = mul i32 %u, %v
 %sum = add i32 %a, %product
 %next = add i64 %i, 1
 %done = icmp eq i64 %next, %end
 br i1 %done, label %exit, label %loop
exit:
 %result = add i32 %sum, %a
 ret i32 %result
}
"#;
    for (old, new) in [
        ("i16, ptr %right, i64 %i", "i16, ptr %right, i64 %start"),
        ("i16, ptr %right", "i8, ptr %right"),
        ("load i16, ptr %q", "load i16, ptr %p"),
        ("mul i32", "udiv i32"),
    ] {
        let other = remelt::parser::parse(&paired.replace(old, new)).unwrap();
        assert!(!generate(&other).unwrap().contains(".zip(rest2)"));
    }
    ir.push_str(paired);
    let mut code = generate(&remelt::parser::parse(&ir).unwrap()).unwrap();
    assert_eq!(code.matches(".zip(rest2)").count(), 1);
    assert_eq!(code.matches("for chunk in rest").count(), 4);
    for (old, new) in [
        ("getelementptr i32,", "getelementptr i8,"),
        ("xor i32", "udiv i32"),
        ("add i64 %i, 1", "add i64 %i, 2"),
        ("icmp eq i64 %next, %end", "icmp eq i64 %next, %i"),
    ] {
        let other = remelt::parser::parse(&ir.replace(old, new)).unwrap();
        assert!(!generate(&other).unwrap().contains("view_stream::<4>"));
    }
    code.push_str(
        r#"
fn main() {
    let input = std::array::from_fn::<_, 35, _>(|i| (i*113+7) as u8);
    let mut data=input;
    for width in [8,16,32,64] {
        let name=format!("stream{width}");
        for base in [1<<32,(1<<32)+1,(1<<32)+34,0,2<<32,u64::MAX] {
            for (start,end) in [(0,1),(1,4),(0,5),(0,36),(2,2),(u64::MAX,2),(1<<40,1)] {
                let args=[base,start,end];
                for fuel in (34..=110).chain([350,400]) {
                    let direct=direct_buffer(&name,&data,&args,fuel).unwrap();
                    let general=with_buffer(&mut data,&args,fuel,|m,all| execute(&name,all,m));
                    assert_eq!(direct,general,"{name} {args:?} {fuel}");
                }
            }
        }
    }
    let base=1u64<<32;
    for (left,right) in [(base,base),(base+1,base+3),(base+29,base),(base,base+34),
        (0,base),(base,0),(base,2<<32),(base,u64::MAX)] {
        for (start,end) in [(0,1),(1,4),(0,17),(1,18),(3,3),(u64::MAX,2)] {
            let args=[left,right,start,end];
            for fuel in (34..=132).chain([289,290,291,350,400]) {
                let direct=direct_buffer("paired",&data,&args,fuel).unwrap();
                let general=with_buffer(&mut data,&args,fuel,|m,all|execute("paired",all,m));
                assert_eq!(direct,general,"paired {args:?} {fuel}");
            }
        }
    }
    assert_eq!(data,input);
}
"#,
    );
    build_and_run(&code, "stream");
}

#[test]
fn owned_exported_storage_is_private_to_each_instance() {
    let ir = r#"
@entries = dso_local global [2 x i32] [i32 40, i32 4], align 4
@slot = private constant [1 x ptr] [ptr @entries]
@delta = global i32 2, align 4
define i32 @tick() {
  %p = load ptr, ptr @slot
  %a = load i32, ptr %p
  %b = load i32, ptr @delta
  %v = add i32 %a, %b
  store i32 %v, ptr %p
  ret i32 %v
}
"#;
    assert!(remelt::parser::parse_with_guest_globals(ir, &["entries"]).is_err());
    let module = remelt::parser::parse_with_guest_globals(ir, &["delta", "entries"]).unwrap();
    let mut code = generate(&module).unwrap();
    code.push_str(
        r#"
fn main() {
    let mut left=Instance::new();
    let mut right=Instance::new();
    for n in 1..=100 {
        assert_eq!(left.run("tick",&[],128),Ok(40+2*n));
        if n%2==0 { assert_eq!(right.run("tick",&[],128),Ok(40+n)); }
    }
    assert_eq!(run("tick",&[],128),Ok(42));
}
"#,
    );
    build_and_run(&code, "owned-globals");
}

#[test]
fn forward_copy_prefix_preserves_edges_fuel_and_overlap() {
    let words = r#"
define i64 @words(ptr %base, i64 %src, i64 %dst, i64 %n) {
entry:
 %s0 = getelementptr i8, ptr %base, i64 %src
 %d0 = getelementptr i8, ptr %base, i64 %dst
 %end = getelementptr i8, ptr %d0, i64 %n
 br label %loop
loop:
 %s = phi ptr [ %s0, %entry ], [ %sn, %loop ]
 %d = phi ptr [ %d0, %entry ], [ %dn, %loop ]
 %v = load i64, ptr %s, align 1
 store i64 %v, ptr %d, align 1
 %dn = getelementptr i8, ptr %d, i64 8
 %sn = getelementptr i8, ptr %s, i64 8
 %more = icmp ult ptr %dn, %end
 br i1 %more, label %loop, label %exit
exit:
 ret i64 %v
}
"#;
    let anchor = "@anchor = private constant i8 1\n";
    let emit =
        |ir: &str| generate(&remelt::parser::parse(&format!("{anchor}{ir}")).unwrap()).unwrap();
    for modified in [
        words.replace("icmp ult", "icmp ule"),
        words.replace("%s, i64 8", "%s, i64 7"),
        words.replace("[ %sn,", "[ %dn,"),
        words.replace("%dn, %end", "%dn, %s"),
        words.replace("label %loop, label %exit", "label %exit, label %loop"),
    ] {
        assert!(!emit(&modified).contains("copy_prefix("));
    }
    let body = &words[words.find(" %v = load").unwrap()..words.find(" %more =").unwrap()];
    let bytes = words
        .replace("@words", "@bytes")
        .replace(
            body,
            r#" %sn = getelementptr i8, ptr %s, i64 1
 %v = load i8, ptr %s, align 1
 %dn = getelementptr i8, ptr %d, i64 1
 store i8 %v, ptr %d, align 1
"#,
        )
        .replace("ret i64 %v", "%out = zext i8 %v to i64\n ret i64 %out");
    let pair = words
        .replace("@words", "@pair")
        .replace(
            body,
            r#" call void @llvm.memcpy.p0.p0.i64(ptr %d, ptr %s, i64 16, i1 false)
 %dh = getelementptr i8, ptr %d, i64 16
 %sh = getelementptr i8, ptr %s, i64 16
 call void @llvm.memcpy.p0.p0.i64(ptr %dh, ptr %sh, i64 16, i1 false)
 %dn = getelementptr i8, ptr %d, i64 32
 %sn = getelementptr i8, ptr %s, i64 32
"#,
        )
        .replace("ret i64 %v", "ret i64 0");
    let ir = format!("{anchor}{words}{bytes}{pair}");
    let module = remelt::parser::parse(&ir).unwrap();
    let mut code = generate(&module).unwrap();
    assert_eq!(code.matches("let advance=copy_prefix(").count(), 3);
    code.push_str("fn main(){\nlet cases: &[(&str,[u64;3],u64,Result<u64,&str>,[u8;256])] = &[\n");
    for name in ["words", "bytes", "pair"] {
        for args in [
            [0, 128, 113],
            [35, 0, 121],
            [0, 35, 121],
            [0, 8, 120],
            [0, 3, 99],
            [0, 0, 99],
            [0, 136, 121],
            [167, 0, 120],
            [0, 128, 0],
        ] {
            let run = |fuel| {
                let mut data = std::array::from_fn::<_, 256, _>(|i| i as u8);
                let result =
                    remelt::interpreter::run_with_buffer(&module, name, &mut data, &args, fuel);
                (result, data)
            };
            let ample = run(5000);
            let mut low = 0;
            let mut high = 5000;
            while high - low > 1 {
                let mid = (low + high) / 2;
                if run(mid) == ample {
                    high = mid;
                } else {
                    low = mid;
                }
            }
            for fuel in [low, high] {
                let (result, data) = run(fuel);
                code.push_str(&format!(
                    "({name:?},{args:?},{fuel},{result:?},{data:?}),\n"
                ));
            }
        }
    }
    code.push_str(
        r#"];
for &(name,args,fuel,expected,bytes) in cases {
    let mut data: [u8;256] = std::array::from_fn(|i|i as u8);
    let result = run_with_buffer(name,&mut data,&args,fuel);
    assert_eq!(result,expected.map_err(String::from),"{name} {args:?} {fuel}");
    assert_eq!(data,bytes);
}
let mut m = Machine::new(5000);
let base = m.alloc(64).unwrap();
let before = m.fuel;
assert_eq!(copy_prefix(&mut m,base,base+3,base+36,1,8,true),Ok(0));
assert_eq!(m.fuel,before);
m.access(base,3).unwrap().copy_from_slice(&[Some(1),Some(2),Some(3)]);
assert_eq!(copy_prefix(&mut m,base,base+3,base+36,1,8,true),Ok(32));
assert_eq!(m.fuel,before-256);
assert_eq!(m.access(base+34,2).unwrap(),&[Some(2),None]);
m.install_global(&[47; 33]).unwrap();
let rom = u64::from(GLOBAL_BASE) << 32;
let left = m.fuel;
for (src,dst) in [(rom+2,base),(rom,base+33),(rom,rom)] {
    assert_eq!(copy_prefix(&mut m,src,dst,dst+33,8,8,true),Ok(0));
    assert_eq!(m.fuel,left);
}
assert_eq!(copy_prefix(&mut m,rom+1,base,base+33,8,8,true),Ok(32));
assert_eq!(m.fuel,left-32);
assert_eq!(m.access(base,32).unwrap(),&[Some(47);32]);
}"#,
    );
    build_and_run(&code, "forward-copy");
}

#[test]
fn split_updates_keep_load_store_order() {
    use std::fmt::Write;
    let mut ir = String::from("@fixed = private constant i64 7\n");
    for w in [8, 16, 32, 64] {
        writeln!(
            ir,
            r#"
define i{w} @update{w}(ptr %base, i64 %a, i64 %b) {{
 %p = getelementptr i8, ptr %base, i64 %a
 %old = load i{w}, ptr %p, align 1
 %q = getelementptr i8, ptr %base, i64 %b
 %other = load i{w}, ptr %q, align 1
 %new = add i{w} %old, %other
 store i{w} %new, ptr %p, align 1
 ret i{w} %other
}}"#
        )
        .unwrap();
    }
    ir.push_str(
        r#"
define i64 @barrier(ptr %p) {
 %old = load i64, ptr %p
 %slot = alloca i64
 store i64 1, ptr %p
 ret i64 %old
}
define i64 @width(ptr %p) {
 %old = load i64, ptr %p
 store i8 1, ptr %p
 ret i64 %old
}
define i64 @separate(ptr %p, ptr %q) {
 %old = load i64, ptr %p
 store i64 1, ptr %q
 ret i64 %old
}
define i64 @padding() {
entry:
"#,
    );
    for i in 0..256 {
        writeln!(ir, " br label %b{i}\nb{i}:").unwrap();
    }
    ir.push_str(" ret i64 0\n}\n");
    let module = remelt::parser::parse(&ir).unwrap();
    let mut code = generate(&module).unwrap();
    assert_eq!(code.matches("read_for_update::<").count(), 4);
    assert_eq!(code.matches("write_update::<").count(), 4);
    for position in [1, 2] {
        let mut invalidated = module.clone();
        let block = &mut invalidated.functions[0].blocks[0];
        let Load(_, _, Reg(pointer)) = block[1] else {
            panic!("expected load");
        };
        // A manually constructed module may overwrite the pointer with the
        // result of the first load or of a later register operation.
        match &mut block[position] {
            Load(d, ..) | Gep(d, ..) => *d = pointer,
            _ => panic!("unexpected definition"),
        }
        assert_eq!(
            generate(&invalidated)
                .unwrap()
                .matches("read_for_update::<")
                .count(),
            3
        );
    }
    // Hand-built IR can reference a missing frame slot. It must never
    // qualify for cached access, even for an intervening operand.
    let invalid = module.functions[0].regs;
    for (position, instruction) in [
        (1, Load(invalid, 8, Reg(3))),
        (2, Gep(5, Reg(invalid), 1, 64, Imm(0))),
        (5, Store(8, Reg(invalid), Reg(3))),
    ] {
        let mut malformed = module.clone();
        malformed.functions[0].blocks[0][position] = instruction;
        assert_eq!(
            generate(&malformed)
                .unwrap()
                .matches("read_for_update::<")
                .count(),
            3
        );
    }
    code.push_str("fn main(){\n");
    for w in [8, 16, 32, 64] {
        let name = format!("update{w}");
        for args in [[1, 1], [1, 2], [1, 8], [2, 1], [16, 1], [1, 16]] {
            for fuel in [46, 47] {
                let mut bytes = std::array::from_fn::<_, 16, _>(|i| (i * 17) as u8);
                let expected =
                    remelt::interpreter::run_with_buffer(&module, &name, &mut bytes, &args, fuel);
                assert_eq!(expected.is_ok(), fuel == 47 && args[0] < 16 && args[1] < 16);
                writeln!(
                    code,
                    r#"{{
let mut data:[u8;16]=std::array::from_fn(|i| (i*17) as u8);
let result=run_with_buffer("{name}",&mut data,&{args:?},{fuel});
assert_eq!(result,Result::<u64,&str>::from({expected:?}).map_err(String::from));
assert_eq!(data,{bytes:?});
}}"#
                )
                .unwrap();
            }
        }
    }
    code.push_str(
        r#"
let mut m=Machine::new(500);
let p=m.alloc(16).unwrap();
m.store(p,64,13).unwrap();
assert_eq!(execute("update64",&[p,0,8],&mut m),Err("uninitialized byte"));
assert_eq!(m.load(p,64),Ok(13));
assert_eq!(execute("update64",&[p,8,16],&mut m),Err("uninitialized byte"));
let ro=0x8000_0000u64 << 32;
assert_eq!(execute("update64",&[ro,0,8],&mut m),Err("out of bounds"));
assert_eq!(execute("update64",&[ro,0,0],&mut m),Err("read-only global"));
}"#,
    );
    build_and_run(&code, "split-updates");
}
