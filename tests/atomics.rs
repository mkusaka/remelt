#![forbid(unsafe_code)]

use remelt::{codegen, interpreter, opt, parser};
use std::{env, fs, path::PathBuf, process::Command};

#[test]
fn read_modify_write_returns_old_and_updates_the_value() {
    for (op, expected) in [
        ("add", 1),
        ("sub", 251),
        ("and", 2),
        ("or", 255),
        ("xor", 253),
        ("nand", 253),
        ("xchg", 3),
        ("uinc_wrap", 0),
        ("udec_wrap", 3),
        ("max", 3),
        ("min", 254),
        ("umax", 254),
        ("umin", 3),
    ] {
        let ir = format!(
            "define i8 @f(ptr %p) {{\n%v = atomicrmw {op} ptr %p, i8 3 monotonic, align 1\nret i8 %v\n}}"
        );
        let m = parser::parse(&ir).unwrap();
        let mut data = [254];
        assert_eq!(
            interpreter::run_with_buffer(&m, "f", &mut data, &[], 100),
            Ok(254)
        );
        assert_eq!(data, [expected], "{op}");
    }
}

#[test]
fn unsupported_atomic_forms_fail_closed() {
    for line in [
        "%x = load atomic i1, ptr %p acquire, align 1",
        "%x = load atomic i32, ptr %p acquire, align 2",
        "%x = load atomic i32, ptr %p acquire",
        "%x = load atomic i32, ptr %p release, align 4",
        "store atomic i32 1, ptr %p acquire, align 4",
        "%x = atomicrmw add ptr %p, i16 1 unordered",
        "%x = atomicrmw volatile or ptr %p, i16 1 monotonic",
        "%x = cmpxchg weak volatile ptr %p, i32 0, i32 1 seq_cst acquire",
        "%x = cmpxchg ptr %p, i16 0, i32 1 seq_cst acquire",
        "%x = cmpxchg ptr %p, i32 0, i32 1 monotonic acquire",
        "%x = cmpxchg ptr %p, i32 0, i32 1 acq_rel release",
        "%x = atomicrmw add ptr %p, ptr null seq_cst",
        "%x = atomicrmw nand ptr %p, float 1.0 monotonic",
        "%x = cmpxchg ptr %p, float 1.0, float 2.0 seq_cst acquire",
        "fence monotonic",
        "fence syncscope(\"singlethread\") seq_cst",
        "%x = fence acquire",
    ] {
        let ir = format!("define void @f(ptr %p) {{\n{line}\nret void\n}}");
        assert!(parser::parse(&ir).is_err(), "{line}");
    }
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn clang_private_memory_matches_both_engines() {
    let dir = env::temp_dir().join(format!("remelt-atomics-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let scratch = Scratch(dir);
    let dir = &scratch.0;
    fs::write(
        dir.join("op.c"),
        r#"
unsigned op(unsigned *p, unsigned val, unsigned expected){
    unsigned x=__atomic_fetch_add(p,val,__ATOMIC_ACQ_REL);
    __atomic_thread_fence(__ATOMIC_SEQ_CST);
    int success=__atomic_compare_exchange_n(p,&expected,17,0,__ATOMIC_SEQ_CST,__ATOMIC_ACQUIRE);
    unsigned y=__atomic_load_n(p,__ATOMIC_ACQUIRE);
    __atomic_store_n(p,y+1,__ATOMIC_RELEASE);
    return x ^ (y*3) ^ expected ^ success;
}
"#,
    )
    .unwrap();
    fs::write(
        dir.join("native.c"),
        r#"
#include <stdio.h>
#include "op.c"
int main(void){
    unsigned values[] = {0,1,17,2147483648u,4294967295u};
    for(unsigned i=0;i<5;i++)for(unsigned j=0;j<5;j++)for(unsigned match=0;match<2;match++){
        unsigned p=values[i], x=values[j], e=p+x+match;
        unsigned result=op(&p,x,e);
        printf("%u %u %u %u %u\n",values[i],x,e,result,p);
    }
}
"#,
    )
    .unwrap();
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    assert!(
        Command::new(&clang)
            .current_dir(dir)
            .args(["-Os", "-S", "-emit-llvm", "op.c", "-o", "op.ll"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new(&clang)
            .current_dir(dir)
            .args(["-O2", "-fuse-ld=mold", "native.c", "-o", "native"])
            .status()
            .unwrap()
            .success()
    );
    let output = Command::new(dir.join("native")).output().unwrap();
    assert!(output.status.success());
    let answers = String::from_utf8(output.stdout).unwrap();
    assert_eq!(answers.lines().count(), 50);
    fs::write(dir.join("answers"), &answers).unwrap();
    let ir = fs::read_to_string(dir.join("op.ll")).unwrap();
    for op in [
        "atomicrmw",
        "cmpxchg",
        "load atomic",
        "store atomic",
        "fence",
    ] {
        assert!(ir.contains(op));
    }
    let mut m = parser::parse(&ir).unwrap();
    for opt in [false, true] {
        if opt {
            opt::promote(&mut m);
            opt::fold(&mut m);
        }
        for line in answers.lines() {
            let v: Vec<u64> = line
                .split_whitespace()
                .map(|s| s.parse().unwrap())
                .collect();
            let mut data = (v[0] as u32).to_le_bytes();
            assert_eq!(
                interpreter::run_with_buffer(&m, "op", &mut data, &v[1..3], 100),
                Ok(v[3])
            );
            assert_eq!(u64::from(u32::from_le_bytes(data)), v[4]);
        }
    }
    let mut rust = codegen::generate(&m).unwrap();
    rust.push_str(
        r#"
fn main(){
    for line in include_str!("answers").lines(){
        let v:Vec<u64>=line.split_whitespace().map(|s|s.parse().unwrap()).collect();
        let mut data=(v[0] as u32).to_le_bytes();
        assert_eq!(run_with_buffer("op",&mut data,&v[1..3],100),Ok(v[3]));
        assert_eq!(u64::from(u32::from_le_bytes(data)),v[4]);
    }
}
"#,
    );
    fs::write(dir.join("generated.rs"), rust).unwrap();
    assert!(
        Command::new("rustc")
            .current_dir(dir)
            .args([
                "--edition=2024",
                "-Dwarnings",
                "-C",
                "link-arg=-fuse-ld=mold",
                "generated.rs",
                "-o",
                "generated"
            ])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new(dir.join("generated"))
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn weak_exchange_can_choose_the_strong_result() {
    for weak in ["", "weak "] {
        let m=parser::parse(&format!("define i1 @exchange(ptr %p, i8 %x) {{\n %pair = cmpxchg {weak}ptr %p, i8 %x, i8 7 seq_cst acquire\n %ok = extractvalue {{ i8, i1 }} %pair, 1\n ret i1 %ok\n}}")).unwrap();
        for x in 0..=255 {
            let mut data = [42u8];
            assert_eq!(
                interpreter::run_with_buffer(&m, "exchange", &mut data, &[x], 100),
                Ok(u64::from(x == 42))
            );
            assert_eq!(data, [if x == 42 { 7 } else { 42 }]);
        }
    }
}

#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
#[test]
fn wrapping_atomics_match_native_for_every_byte_pair() {
    let dir = env::temp_dir().join(format!("remelt-atomic-wrap-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let scratch = Scratch(dir);
    let dir = &scratch.0;
    let ir = r#"
define i8 @inc(ptr %p, i8 %limit) {
  %old = atomicrmw uinc_wrap ptr %p, i8 %limit monotonic, align 1
  ret i8 %old
}
define i8 @dec(ptr %p, i8 %limit) {
  %old = atomicrmw udec_wrap ptr %p, i8 %limit seq_cst, align 1
  ret i8 %old
}
"#;
    fs::write(dir.join("wrap.ll"), ir).unwrap();
    fs::write(
        dir.join("driver.c"),
        r#"
#include <stdio.h>
typedef unsigned char byte;
byte inc(byte *, byte);
byte dec(byte *, byte);
int main(void) {
    for(unsigned x=0;x<256;x++) for(unsigned y=0;y<256;y++) {
        byte p=x,q=x;
        byte a=inc(&p,y), b=dec(&q,y);
        putchar(a); putchar(p); putchar(b); putchar(q);
    }
}
"#,
    )
    .unwrap();
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    assert!(
        Command::new(clang)
            .current_dir(dir)
            .args([
                "-O2",
                "-fuse-ld=mold",
                "wrap.ll",
                "driver.c",
                "-o",
                "reference"
            ])
            .status()
            .unwrap()
            .success()
    );
    let native = Command::new(dir.join("reference")).output().unwrap();
    assert!(native.status.success());
    assert_eq!(native.stdout.len(), 256 * 256 * 4);
    fs::write(dir.join("answers.bin"), &native.stdout).unwrap();
    let mut module = parser::parse(ir).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut module);
            opt::narrow_unsigned(&mut module);
            opt::fold(&mut module);
        }
        for (i, want) in native.stdout.as_chunks::<2>().0.iter().enumerate() {
            let mut byte = [(i >> 9) as u8];
            let name = if i % 2 == 0 { "inc" } else { "dec" };
            let result = interpreter::run_with_buffer(
                &module,
                name,
                &mut byte,
                &[((i >> 1) & 255) as u64],
                100,
            )
            .unwrap();
            assert_eq!([result as u8, byte[0]], *want, "case {i}");
        }
    }
    let mut rust = codegen::generate(&module).unwrap();
    rust.push_str(
        r#"
fn main() {
    for (i,want) in include_bytes!("answers.bin").chunks_exact(2).enumerate() {
        let mut byte=[(i>>9) as u8];
        let name=if i%2==0 {"inc"} else {"dec"};
        let result=run_with_buffer(name,&mut byte,&[((i>>1)&255) as u64],100).unwrap();
        assert_eq!([result as u8,byte[0]],want,"case {i}");
    }
}
"#,
    );
    fs::write(dir.join("run.rs"), rust).unwrap();
    assert!(
        Command::new("rustc")
            .current_dir(dir)
            .args([
                "--edition=2024",
                "-Funsafe-code",
                "-Dwarnings",
                "-C",
                "link-arg=-fuse-ld=mold",
                "run.rs"
            ])
            .status()
            .unwrap()
            .success()
    );
    assert!(Command::new(dir.join("run")).status().unwrap().success());
}

#[test]
fn pointer_operations_preserve_object_identity_and_fp_exchanges_preserve_payloads() {
    let mut ir = String::from(
        r#"
define i8 @guest(i1 %success) {
  %a = alloca i8
  %b = alloca i8
  %slot = alloca ptr, align 8
  store i8 2, ptr %a
  store i8 7, ptr %b
  store atomic ptr %a, ptr %slot release, align 8
  %before = atomicrmw xchg ptr %slot, ptr %b acq_rel, align 8
  %compare = select i1 %success, ptr %b, ptr null
  %out = cmpxchg weak ptr %slot, ptr %compare, ptr %a seq_cst acquire
  %observed = extractvalue {ptr,i1} %out, 0
  %after = load atomic ptr, ptr %slot acquire, align 8
  %x = load i8, ptr %before
  %y = load i8, ptr %observed
  %z = load i8, ptr %after
  %sum = add i8 %x, %y
  %total = add i8 %sum, %z
  ret i8 %total
}
"#,
    );
    for (ty, width) in [("float", 32), ("double", 64)] {
        ir.push_str(&format!(
            r#"
define i{width} @fp{width}({ty} %x, {ty} %y) {{
  %p = alloca {ty}, align 8
  store atomic {ty} %x, ptr %p release, align 8
  %old = atomicrmw xchg ptr %p, {ty} %y seq_cst, align 8
  %new = load atomic {ty}, ptr %p acquire, align 8
  %a = bitcast {ty} %old to i{width}
  %b = bitcast {ty} %new to i{width}
  %result = sub i{width} %a, %b
  ret i{width} %result
}}
"#
        ));
    }
    let mut module = parser::parse(&ir).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut module);
            opt::fold(&mut module);
        }
        assert_eq!(interpreter::run(&module, "guest", &[0], 100), Ok(16));
        assert_eq!(interpreter::run(&module, "guest", &[1], 100), Ok(11));
        for (entry, x, y, mask) in [
            ("fp32", 0x7f80_0001u64, 1u64 << 31, u32::MAX as u64),
            ("fp64", 0x7ff0_0000_0000_0001, 1u64 << 63, u64::MAX),
        ] {
            assert_eq!(
                interpreter::run(&module, entry, &[x, y], 100),
                Ok(x.wrapping_sub(y) & mask)
            );
        }
        codegen::generate(&module).unwrap();
    }
}
