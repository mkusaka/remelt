#![forbid(unsafe_code)]
//! Compare inline stack storage with the general runtime on the same leaf bodies.
use remelt::{Inst, Val, codegen, parser};
use std::{env, fs, process::Command};

const IR: &str = r#"
define i64 @locals(i64 %v) {
  %a = alloca i64
  %b = alloca i8
  %p = getelementptr i8, ptr %a, i64 3
  store i64 %v, ptr %a
  store i8 255, ptr %p
  %x = load i64, ptr %a
  ret i64 %x
}
define ptr @escape() {
  %a = alloca i32
  ret ptr %a
}
define i8 @read(ptr %addr) {
  %a = alloca i8
  store i8 1, ptr %a
  %v = load i8, ptr %addr
  ret i8 %v
}
define i8 @update(ptr %addr) {
  %a = alloca i8
  store i8 42, ptr %addr
  %v = load i8, ptr %addr
  ret i8 %v
}
define i8 @uninit() {
  %a = alloca i8
  %v = load i8, ptr %a
  ret i8 %v
}
"#;

#[test]
fn leaf_gate_is_module_wide_and_bounds_entry_storage() {
    let original = parser::parse(IR).unwrap();
    let specialized =
        |m: &remelt::Module| codegen::generate(m).unwrap().contains("const STACK_SLOTS:");
    assert!(specialized(&original));
    for inst in [
        Inst::Alloca(1, 9),
        Inst::Br(0),
        Inst::Cond(Val::Imm(1), 0, 1),
        Inst::Cond(Val::Imm(1), 1, 0),
        Inst::Call(None, 1, vec![]),
        Inst::Malloc(1, Val::Imm(1)),
        Inst::Fill(Val::Imm(0), Val::Imm(0), Val::Imm(0)),
    ] {
        let mut m = original.clone();
        m.functions[0].blocks[0].insert(0, inst);
        assert!(!specialized(&m));
    }
    let mut m = original.clone();
    m.functions[0]
        .blocks
        .push(vec![Inst::Alloca(1, 1), Inst::Ret(None)]);
    assert!(!specialized(&m));
    let mut m = original.clone();
    m.functions[0].regs = 129;
    assert!(!specialized(&m));
    let mut m = original.clone();
    m.writable.push(vec![0]);
    assert!(!specialized(&m));
    let mut m = original;
    for count in 3..=9 {
        let f = &mut m.functions[0];
        f.blocks[0].insert(0, Inst::Alloca(f.regs, 8));
        f.regs += 1;
        assert_eq!(specialized(&m), count <= 8);
    }
}

#[test]
fn byte_aliases_sessions_fuel_and_buffer_traps_match_general_storage() {
    let leaf = codegen::generate(&parser::parse(IR).unwrap()).unwrap();
    assert!(leaf.contains("const STACK_SLOTS: usize = 2;"));
    assert!(!leaf.contains("BTreeMap"));
    // The additional function is never invoked. Its large allocation forces
    // the original storage implementation for every function in the module.
    let mut fallback = String::from(IR);
    fallback.push_str("define void @large() {\n %a = alloca [9 x i8]\n ret void\n}\n");
    let general = codegen::generate(&parser::parse(&fallback).unwrap()).unwrap();
    assert!(!general.contains("const STACK_SLOTS:"));
    let dir = env::temp_dir().join(format!("remelt-leaf-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("leaf.rs"), leaf).unwrap();
    fs::write(dir.join("general.rs"), general).unwrap();
    fs::write(dir.join("entry.rs"), r#"
#![forbid(unsafe_code)]
mod general;
mod leaf;
fn main() {
    let mut before = general::Instance::new();
    let mut after = leaf::Instance::new();
    for n in 1..100 {
        let id = (3*n-2) << 32;
        assert_eq!(before.run("escape", &[], 2), Ok(id));
        assert_eq!(after.run("escape", &[], 2), Ok(id));
        let v = n*0xfafafa;
        assert_eq!(before.run("locals", &[v], 7), Ok(v | 0xff000000));
        assert_eq!(after.run("locals", &[v], 7), Ok(v | 0xff000000));
    }
    for expected in ["invalid allocation", "instance closed"] {
        assert_eq!(before.run("read", &[1<<32], 99), Err(expected.into()));
        assert_eq!(after.run("read", &[1<<32], 99), Err(expected.into()));
    }
    let mut fresh = leaf::Instance::new();
    assert_eq!(fresh.run("locals", &[0], 7), Ok(0xff000000));
    assert_eq!(fresh.run("uninit", &[], 3), Err("uninitialized byte".into()));
    for f in ["read", "update", "uninit"] {
        for addr in [0, 1, 1<<32, (1<<32)+1, 2<<32, 1<<63, u64::MAX] {
            for fuel in 0..=9 {
                let args: &[u64] = if f == "uninit" { &[] } else { &[addr] };
                assert_eq!(general::run(f, args, fuel), leaf::run(f, args, fuel));
            }
        }
        for size in [0usize, 1, 3, 8, 257] {
            for fuel in [0, 3, 4, 5, 6, u64::MAX] {
                let mut a = vec![61; size];
                let mut b = a.clone();
                assert_eq!(general::run_with_buffer(f, &mut a, &[], fuel),
                           leaf::run_with_buffer(f, &mut b, &[], fuel));
                assert_eq!(a,b);
            }
        }
    }
    let mut full = vec![61; 16*1024*1024];
    assert_eq!(leaf::run_with_buffer("update", &mut full, &[], 0), Err("out of fuel".into()));
    assert_eq!(leaf::run_with_buffer("update", &mut full, &[], u64::MAX), Err("memory limit".into()));
    assert_eq!(full[0], 61);
}
"#).unwrap();
    let mut rustc = Command::new("rustc");
    rustc
        .current_dir(&dir)
        .args(["--edition=2024", "-Dwarnings", "entry.rs", "-o", "entry"]);
    if cfg!(target_os = "linux") {
        rustc.args(["-C", "link-arg=-fuse-ld=mold"]);
    }
    let result = rustc.status().unwrap().success()
        && Command::new(dir.join("entry")).status().unwrap().success();
    fs::remove_dir_all(dir).unwrap();
    assert!(result);
}
