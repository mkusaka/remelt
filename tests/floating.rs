#![forbid(unsafe_code)]
//! Use native Clang as the oracle for finite floating-point bit patterns.
use remelt::{codegen, interpreter, opt, parser};
use std::{env, fmt::Write, fs, process::Command};

#[test]
fn native_float_bits_match_both_engines() {
    let tmp = env::temp_dir().join(format!("remelt-floating-{}", std::process::id()));
    fs::create_dir(&tmp).unwrap();
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    let run = |cmd: &mut Command| {
        let out = cmd.current_dir(&tmp).output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    fs::write(
        tmp.join("float.c"),
        r#"
 float adjust(float x, float y) {
    return x < y ? x * 1.25f + y : x / 3.0f - y;
 }
 double scale(double x, int n) {
    return (double)((float)x) - (double)n * 0.125;
 }
 "#,
    )
    .unwrap();
    fs::write(
        tmp.join("driver.c"),
        r#"
 #include <stdio.h>
 float adjust(float, float);
 double scale(double, int);
 int main(void){
   for(int i=-256;i<=256;i++){
     union { float f; unsigned u; } a = {adjust(i*0.25f,2.75f)};
     union { double f; unsigned long long u; } b = {scale(i/11.0,i)};
     printf("%u %llu\n",a.u,b.u);
   }
 }
 "#,
    )
    .unwrap();
    for level in ["-O0", "-O2"] {
        run(Command::new(&clang).args([
            level,
            "-ffp-contract=off",
            "-S",
            "-emit-llvm",
            "float.c",
            "-o",
            "float.ll",
        ]));
        let mut cc = Command::new(&clang);
        if cfg!(target_os = "linux") {
            cc.arg("-fuse-ld=mold");
        }
        run(cc.args(["driver.c", "float.ll", "-o", "reference"]));
        let native = run(&mut Command::new(tmp.join("reference")));
        let mut m = parser::parse(&fs::read_to_string(tmp.join("float.ll")).unwrap()).unwrap();
        opt::promote(&mut m);
        opt::fold(&mut m);
        let mut observed = String::new();
        for i in -256i32..=256 {
            let a = interpreter::run(
                &m,
                "adjust",
                &[
                    u64::from((i as f32 * 0.25).to_bits()),
                    u64::from(2.75f32.to_bits()),
                ],
                500,
            )
            .unwrap();
            let b = interpreter::run(
                &m,
                "scale",
                &[(f64::from(i) / 11.0).to_bits(), i as u64],
                500,
            )
            .unwrap();
            writeln!(observed, "{a} {b}").unwrap();
        }
        assert_eq!(observed.as_bytes(), native);
        let mut rust = codegen::generate(&m).unwrap();
        rust.push_str(r#"
    fn main(){
        for i in -256i32..=256{
            let a=run("adjust",&[u64::from((i as f32*0.25).to_bits()),u64::from(2.75f32.to_bits())],500).unwrap();
            let b=run("scale",&[(f64::from(i)/11.0).to_bits(),i as u64],500).unwrap();
            println!("{a} {b}");
        }
    }
    "#);
        fs::write(tmp.join("float.rs"), rust).unwrap();
        let mut rustc = Command::new("rustc");
        if cfg!(target_os = "linux") {
            rustc.args(["-C", "link-arg=-fuse-ld=mold"]);
        }
        run(rustc.args([
            "--edition=2024",
            "-Dwarnings",
            "-O",
            "float.rs",
            "-o",
            "translated",
        ]));
        assert_eq!(run(&mut Command::new(tmp.join("translated"))), native);
    }
    fs::remove_dir_all(tmp).unwrap();
}
