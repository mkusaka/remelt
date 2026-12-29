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
        "%x = cmpxchg weak ptr %p, i32 0, i32 1 seq_cst acquire",
        "%x = cmpxchg ptr %p, i16 0, i32 1 seq_cst acquire",
        "%x = cmpxchg ptr %p, i32 0, i32 1 monotonic acquire",
        "%x = cmpxchg ptr %p, i32 0, i32 1 acq_rel release",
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
