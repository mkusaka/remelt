#![forbid(unsafe_code)]
use remelt::{codegen::generate, parser::parse};
use std::{env, fs, path::PathBuf, process::Command};

struct Build(PathBuf);
impl Drop for Build {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Build {
    fn new(name: &str) -> Self {
        let path = env::temp_dir().join(format!("remelt-counted-{name}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn run(&self, cmd: &mut Command) -> Vec<u8> {
        let result = cmd.current_dir(&self.0).output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    }

    fn rust(&self, code: &str) -> Vec<u8> {
        fs::write(self.0.join("generated.rs"), code).unwrap();
        let mut rustc = Command::new("rustc");
        if cfg!(target_os = "linux") {
            rustc.args(["-C", "link-arg=-fuse-ld=mold"]);
        }
        let binary = self.0.join(format!("generated{}", env::consts::EXE_SUFFIX));
        self.run(
            rustc
                .args([
                    "--edition=2024",
                    "-Funsafe-code",
                    "-Dwarnings",
                    "-O",
                    "generated.rs",
                    "-o",
                ])
                .arg(&binary),
        );
        self.run(&mut Command::new(binary))
    }
}

#[test]
fn clang_reduction_matches_native_and_interpreter() {
    let build = Build::new("reduce");
    fs::write(
        build.0.join("reduce.c"),
        r#"
unsigned reduce(unsigned n, unsigned x) {
    for (unsigned i=0;i<n;++i) x ^= i * 33;
    return x;
}
"#,
    )
    .unwrap();
    fs::write(
        build.0.join("main.c"),
        r#"
#include <stdio.h>
unsigned reduce(unsigned, unsigned);
int main(void) {
    for (unsigned i=0;i<256;++i) printf("%u\n",reduce(i, i*2654435761u));
}
"#,
    )
    .unwrap();
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    build.run(Command::new(&clang).args([
        "-O1",
        "-S",
        "-emit-llvm",
        "reduce.c",
        "-o",
        "reduce.ll",
    ]));
    let binary = build.0.join(format!("native{}", env::consts::EXE_SUFFIX));
    let mut cc = Command::new(&clang);
    if cfg!(target_os = "linux") {
        cc.arg("-fuse-ld=mold");
    }
    build.run(cc.args(["-O3", "reduce.ll", "main.c", "-o"]).arg(&binary));
    let expected = build.run(&mut Command::new(binary));
    let mut module = parse(&fs::read_to_string(build.0.join("reduce.ll")).unwrap()).unwrap();
    for optimize in [false, true] {
        if optimize {
            remelt::opt::fold(&mut module);
            remelt::opt::promote(&mut module);
            remelt::opt::narrow_unsigned(&mut module);
        }
        let mut actual = String::new();
        for n in 0..256u32 {
            let x = n.wrapping_mul(2654435761);
            let y =
                remelt::interpreter::run(&module, "reduce", &[n.into(), x.into()], 10000).unwrap();
            actual.push_str(&format!("{y}\n"));
        }
        assert_eq!(actual.as_bytes(), expected);
        let mut generated = generate(&module).unwrap();
        generated.push_str(
            r#"
fn main(){
    for n in 0..256u32 {
        println!("{}",entry_0(&[n.into(),n.wrapping_mul(2654435761).into()],10000).unwrap());
    }
}
"#,
        );
        assert_eq!(build.rust(&generated), expected);
    }
}

#[test]
fn countdown_wraparound_and_last_phi_values() {
    let mut ir = String::new();
    for (name, op, step) in [
        ("add", "add", 1),
        ("sub", "sub", 1),
        ("neg", "add", -1),
        ("pos", "sub", -1),
    ] {
        for observe in ["i", "next"] {
            ir.push_str(&format!(
                r#"
define i8 @{name}_{observe}(i3 %initial, i3 %end) {{
entry:
  br label %loop
loop:
  %i = phi i3 [ %initial, %entry ], [ %next, %loop ]
  %x = phi i8 [ 21, %entry ], [ %y, %loop ]
  %y = phi i8 [ 37, %entry ], [ %x, %loop ]
  %next = {op} i3 %i, {step}
  %done = icmp eq i3 %end, %{observe}
  br i1 %done, label %exit, label %loop
exit:
  %last = zext i3 %i to i8
  %r = add i8 %x, %last
  ret i8 %r
}}
"#
            ));
        }
    }
    ir.push_str(
        r#"
define i64 @full(i64 %end) {
entry:
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %next, %loop ]
  %next = add i64 %i, 1
  %again = icmp ne i64 %next, %end
  br i1 %again, label %loop, label %exit
exit:
  ret i64 %i
}
"#,
    );
    let mut code = generate(&parse(&ir).unwrap()).unwrap();
    assert_eq!(code.matches("let backedges=").count(), 9);
    assert!(!code.contains("continue;"));
    code.push_str(
        r#"
fn main(){
    for a in 0..8u64 {
        for z in 0..8u64 {
            for (id,f) in [dag0,dag1,dag2,dag3,dag4,dag5,dag6,dag7].into_iter().enumerate() {
                let mut x=21;
                let mut i=a;
                let mut trips=0;
                loop {
                    trips+=1;
                    let next=(i+if id<2||id>=6{1}else{7})%8;
                    if (if id%2==0{i}else{next})==z { break }
                    x=58-x;
                    i=next;
                }
                for budget in 0..=54 {
                    let mut left=budget;
                    let result=f(&[a+8,z+16],&mut left);
                    let spent=if budget<1 {0} else if budget<1+6*trips {1+(budget-1)/6*6}
                              else if budget<4+6*trips {1+6*trips} else {4+6*trips};
                    assert_eq!(left,budget-spent);
                    assert_eq!(result,if budget>=4+6*trips{Ok(x+i)}else{Err("out of fuel")});
                }
            }
        }
    }
    // The post-increment zero-to-zero path needs 2^64 visits.
    assert_eq!(entry_8(&[0],u64::MAX),Err("out of fuel"));
    assert_eq!(entry_8(&[2],10),Ok(1));
}
"#,
    );
    Build::new("small").rust(&code);
}

#[test]
fn changing_limits_and_traps_keep_per_visit_checks() {
    for (extra, limit) in [
        ("%bad = udiv i32 %i, 0", "%n"),
        ("%moving = add i32 %i, 3", "%moving"),
    ] {
        let ir = format!(
            r#"
define i32 @f(i32 %n) {{
entry:
  br label %loop
loop:
  %i = phi i32 [ 0, %entry ], [ %next, %loop ]
  {extra}
  %next = add i32 %i, 1
  %done = icmp eq i32 %next, {limit}
  br i1 %done, label %exit, label %loop
exit:
  ret i32 %i
}}
"#
        );
        let code = generate(&parse(&ir).unwrap()).unwrap();
        assert!(!code.contains("let backedges="));
        assert!(code.contains("continue;"));
    }
}

#[test]
fn max_forward_chain_skips_untaken_trapping_blocks() {
    let mut ir = String::from(
        "define i8 @chain(i1 %skip, i8 %denom) {\nentry:\n  br i1 %skip, label %b63, label %b1\n",
    );
    for i in 1..63 {
        ir.push_str(&format!(
            "b{i}:\n  %v{i} = udiv i8 {i}, %denom\n  br label %b{}\n",
            i + 1
        ));
    }
    ir.push_str("b63:\n  %p = phi i8 [ 99, %entry ], [ %v62, %b62 ]\n  ret i8 %p\n}\n");
    let mut code = generate(&parse(&ir).unwrap()).unwrap();
    assert!(code.contains("break 'b63;"));
    assert!(!code.contains("let mut pc="));
    code.push_str(
        r#"
fn main() {
    assert_eq!(entry_0(&[1,0],3),Ok(99));
    assert_eq!(entry_0(&[1,0],2),Err("out of fuel"));
    assert_eq!(entry_0(&[0,2],127),Ok(31));
    assert_eq!(entry_0(&[0,2],126),Err("out of fuel"));
    assert_eq!(entry_0(&[0,0],2),Err("out of fuel"));
    assert_ne!(entry_0(&[0,0],3).unwrap_err(),"out of fuel");
}
"#,
    );
    Build::new("forward").rust(&code);
}
