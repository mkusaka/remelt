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
    for level in ["-O1", "-O2", "-O3"] {
        build.run(Command::new(&clang).args([
            level,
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
                let y = remelt::interpreter::run(&module, "reduce", &[n.into(), x.into()], 10000)
                    .unwrap();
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

#[test]
fn stride_reachability_including_mismatched_low_bits() {
    let mut ir = String::new();
    for (name, k) in [
        ("up", 2),
        ("down", -2),
        ("four", 4),
        ("reverse", -4),
        ("half", 8),
    ] {
        for observed in ["i", "next"] {
            ir.push_str(&format!(
                r#"
define i4 @{name}_{observed}(i4 %start, i4 %end) {{
entry:
  br label %body
body:
  %i = phi i4 [ %start, %entry ], [ %next, %body ]
  %next = add i4 %i, {k}
  %again = icmp ne i4 %{observed}, %end
  br i1 %again, label %body, label %exit
exit:
  ret i4 %i
}}
"#
            ));
        }
    }
    let mut code = generate(&parse(&ir).unwrap()).unwrap();
    assert_eq!(code.matches("let backedges=").count(), 10);
    code.push_str(
        r#"
fn main(){
    for (idx,fun) in [dag0,dag1,dag2,dag3,dag4,dag5,dag6,dag7,dag8,dag9].into_iter().enumerate() {
        let stride=[2,14,4,12,8][idx/2];
        for a in 0..16 {
            for b in 0..16 {
                for budget in 0..=35 {
                    let mut i=a;
                    let mut expected=Err("out of fuel");
                    let mut left=budget;
                    if left>0 {
                        left-=1;
                        while left>=4 {
                            left-=4;
                            let next=(i+stride)%16;
                            if (if idx%2==0{i}else{next})==b {
                                if left>0 {
                                    left-=1;
                                    expected=Ok(i);
                                }
                                break;
                            }
                            i=next;
                        }
                    }
                    let mut fuel=budget;
                    assert_eq!(fun(&[a,b],&mut fuel),expected);
                    assert_eq!(fuel,left);
                }
            }
        }
        let mut max=u64::MAX;
        assert_eq!(fun(&[0,1],&mut max),Err("out of fuel"));
    }
}
"#,
    );
    Build::new("stride").rust(&code);
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn vectorized_read_only_reductions_match_native_and_the_machine() {
    let build = Build::new("arrays");
    let mut c = String::new();
    let mut driver = String::from("#include <stdio.h>\n");
    let operations = [
        ("sum", "+"),
        ("product", "*"),
        ("all", "&"),
        ("any", "|"),
        ("parity", "^"),
    ];
    for (op, symbol) in operations {
        c.push_str(&format!("unsigned {op}(const unsigned *x,unsigned n,unsigned y) {{ for(unsigned i=0;i<n;++i) y {symbol}= x[i]; return y; }}\n"));
        driver.push_str(&format!(
            "unsigned {op}(const unsigned *,unsigned,unsigned);\n"
        ));
    }
    driver.push_str(
        "int main(void){unsigned x[65]; for(unsigned i=0;i<65;++i)x[i]=(i*2654435761u)|1u;\n",
    );
    for (op, _) in operations {
        driver.push_str(&format!(
            "for(unsigned n=0;n<=65;++n)printf(\"%u\\n\",{op}(x,n,0x13579bdfu));\n"
        ));
    }
    driver.push_str("}\n");
    fs::write(build.0.join("arrays.c"), c).unwrap();
    fs::write(build.0.join("driver.c"), driver).unwrap();
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    for level in ["-O2", "-O3"] {
        build.run(Command::new(&clang).args([
            level,
            "-S",
            "-emit-llvm",
            "arrays.c",
            "-o",
            "arrays.ll",
        ]));
        build.run(Command::new(&clang).args([
            level,
            "-fuse-ld=mold",
            "arrays.ll",
            "driver.c",
            "-o",
            "native",
        ]));
        let expected = build.run(&mut Command::new(build.0.join("native")));
        let mut module = parse(&fs::read_to_string(build.0.join("arrays.ll")).unwrap()).unwrap();
        for optimize in [false, true] {
            if optimize {
                remelt::opt::fold(&mut module);
                remelt::opt::promote(&mut module);
                remelt::opt::narrow_unsigned(&mut module);
            }
            let mut got = String::new();
            let mut data: Vec<_> = (0..65u32)
                .flat_map(|i| (i.wrapping_mul(2654435761) | 1).to_le_bytes())
                .collect();
            for (op, _) in operations {
                for n in 0..=65 {
                    let word = remelt::interpreter::run_with_buffer(
                        &module,
                        op,
                        &mut data,
                        &[n, 0x13579bdf],
                        10000,
                    )
                    .unwrap();
                    got.push_str(&format!("{word}\n"));
                }
            }
            assert_eq!(got.as_bytes(), expected);
            let mut code = generate(&module).unwrap();
            assert!(!code.contains("let backedges="));
            code.push_str(r#"
fn main(){
    let mut data:Vec<_>=(0..65u32).flat_map(|i|(i.wrapping_mul(2654435761)|1).to_le_bytes()).collect();
    for (name,fun) in [(BUFFER_NAME_0,buffer_0 as fn(&[u8],&[u64;2],u64)->Trap<u64>),
                       (BUFFER_NAME_1,buffer_1),(BUFFER_NAME_2,buffer_2),(BUFFER_NAME_3,buffer_3),(BUFFER_NAME_4,buffer_4)] {
        for n in 0..=66 {
            let args=[n,0x13579bdf];
            let view=fun(&data,&args,10000);
            let general=with_buffer(&mut data,&args,10000,|m,all|execute(name,all,m));
            assert_eq!(view,general);
            if n==66 { assert_eq!(view,Err("out of bounds")); }
            else { println!("{}",view.unwrap()); }
        }
    }
}
"#);
            assert_eq!(build.rust(&code), expected);
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn clang_array_kernels_match_entire_buffers() {
    let build = Build::new("kernels");
    let mut c = String::new();
    let mut driver = String::from("#include <stdio.h>\n");
    let cases = [
        ("peak", "unsigned", "if (p[i]>x) x=p[i]"),
        ("floor_value", "unsigned", "if (p[i]<x) x=p[i]"),
        ("highest", "int", "if ((int)p[i]>(int)x) x=(unsigned)p[i]"),
        ("lowest", "int", "if ((int)p[i]<(int)x) x=(unsigned)p[i]"),
        ("energy", "unsigned char", "x+=p[i]*p[i]"),
        ("intensity", "unsigned char", "x+=p[i]"),
        ("integrate", "signed char", "x+=(unsigned)p[i]"),
        ("dot", "unsigned", "x+=p[i]*p[i+n]"),
        ("blend", "unsigned", "p[i]=p[i]*3+x"),
    ];
    for (op, ty, body) in cases {
        let prototype = format!("unsigned {op}({ty} *p,unsigned n,unsigned x)");
        c.push_str(&format!(
            "{prototype} {{ for(unsigned i=0;i<n;++i) {{ {body}; }} return x; }}\n"
        ));
        driver.push_str(&format!("{prototype};\n"));
    }
    driver.push_str("int main(void){unsigned x[130],r;\n");
    for (op, ty, _) in cases {
        driver.push_str(&format!(
            r#"
        for(unsigned n=0;n<=65;++n){{
            for(unsigned i=0;i<130;++i) x[i]=i*2654435761u+0x8956a31eu;
            r={op}(({ty}*)x,n,0x13579bdfu);
            fwrite(&r,sizeof r,1,stdout);
            fwrite(x,sizeof x,1,stdout);
        }}
"#
        ));
    }
    driver.push_str("}\n");
    fs::write(build.0.join("kernels.c"), c).unwrap();
    fs::write(build.0.join("driver.c"), driver).unwrap();
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    for level in ["-O2", "-O3"] {
        build.run(Command::new(&clang).args([
            level,
            "-S",
            "-emit-llvm",
            "kernels.c",
            "-o",
            "kernels.ll",
        ]));
        build.run(Command::new(&clang).args([
            level,
            "-fuse-ld=mold",
            "kernels.ll",
            "driver.c",
            "-o",
            "native",
        ]));
        let expected = build.run(&mut Command::new(build.0.join("native")));
        assert_eq!(expected.len(), cases.len() * 66 * 524);
        let mut module = parse(&fs::read_to_string(build.0.join("kernels.ll")).unwrap()).unwrap();
        for optimize in [false, true] {
            if optimize {
                remelt::opt::fold(&mut module);
                remelt::opt::promote(&mut module);
                remelt::opt::narrow_unsigned(&mut module);
            }
            let mut code = generate(&module).unwrap();
            let names = cases.map(|row| row.0);
            let input: Vec<_> = (0..130u32)
                .flat_map(|i| {
                    i.wrapping_mul(2654435761)
                        .wrapping_add(0x8956a31e)
                        .to_le_bytes()
                })
                .collect();
            let mut oracle = expected.chunks(524);
            for op in names {
                for n in 0..=65 {
                    let mut data = input.clone();
                    let result = remelt::interpreter::run_with_buffer(
                        &module,
                        op,
                        &mut data,
                        &[n, 0x13579bdf],
                        100000,
                    )
                    .unwrap();
                    let row = oracle.next().unwrap();
                    assert_eq!(
                        (result as u32).to_le_bytes(),
                        row[..4],
                        "{op} n={n} {level}"
                    );
                    assert_eq!(data, &row[4..], "{op} n={n} {level}");
                }
            }
            code.push_str(&format!("const NAMES:[&str;9]={names:?};\n"));
            code.push_str(r#"
fn main(){
    use std::io::Write;
    let input:Vec<_>=(0..130u32).flat_map(|i|i.wrapping_mul(2654435761).wrapping_add(0x8956a31e).to_le_bytes()).collect();
    let mut out=std::io::stdout().lock();
    for op in NAMES {
        for n in 0..=65 {
            let mut data=input.clone();
            let result=run_with_buffer(op,&mut data,&[n,0x13579bdf],100000).unwrap();
            out.write_all(&(result as u32).to_le_bytes()).unwrap();
            out.write_all(&data).unwrap();
        }
    }
    let mut data=input.clone();
    assert_eq!(run_with_buffer("blend",&mut data,&[131,0],100000),Err("out of bounds".into()));
    assert_eq!(input,data);
}
"#);
            let actual = build.rust(&code);
            assert_eq!(actual.len(), expected.len());
            for (i, (a, b)) in actual.chunks(524).zip(expected.chunks(524)).enumerate() {
                assert_eq!(a, b, "{} n={} {level}", names[i / 66], i % 66);
            }
        }
    }
}
