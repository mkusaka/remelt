#![forbid(unsafe_code)]
use remelt::{codegen::generate, parser::parse};
use std::{env, fs, process::Command};

#[test]
fn checked_division_without_arithmetic_dispatch() {
    let mut ir = String::new();
    for w in [1, 3, 8, 17, 32, 63, 64] {
        for op in ["udiv", "urem"] {
            ir.push_str(&format!(
                "define i{w} @{op}_{w}(i{w} %a, i{w} %b) {{\n  %r = {op} i{w} %a, %b\n  ret i{w} %r\n}}\n"
            ));
        }
    }
    let mut code = generate(&parse(&ir).unwrap()).unwrap();
    assert!(!code.contains("fn bin("));
    code.push_str(
        r#"
fn main() {
    for width in [1,3,8,17,32,63,64] {
        let mask = u64::MAX >> (64-width);
        for op in ["udiv", "urem"] {
            let name = format!("{op}_{width}");
            for a in (0..=255).chain([u64::MAX, mask, 1<<63, 1<<32]) {
                for b in (0..=255).chain([u64::MAX, mask, 1<<63, 1<<32]) {
                    let x=a&mask;
                    let y=b&mask;
                    let expected = if y==0 {Err("division by zero".to_owned())}
                        else if op=="udiv" { Ok(x/y) } else { Ok(x%y) };
                    assert_eq!(run(&name,&[a,b],2),expected);
                }
            }
            assert_eq!(run(&name,&[1,0],1), Err("out of fuel".to_owned()));
        }
    }
}
"#,
    );
    let dir = env::temp_dir().join(format!("remelt-div-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("division.rs"), code).unwrap();
    let mut rustc = Command::new("rustc");
    if cfg!(target_os = "linux") {
        rustc.args(["-C", "link-arg=-fuse-ld=mold"]);
    }
    let binary = dir.join(format!("division{}", env::consts::EXE_SUFFIX));
    assert!(
        rustc
            .current_dir(&dir)
            .args([
                "--edition=2024",
                "-O",
                "-Funsafe-code",
                "-Dwarnings",
                "division.rs",
                "-o"
            ])
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    assert!(Command::new(binary).status().unwrap().success());
    fs::remove_dir_all(dir).unwrap();
}
