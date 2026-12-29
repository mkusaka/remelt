#![forbid(unsafe_code)]
//! Link generated Rust as an optimized library and call it from a separate crate.
use std::{env, fs, path::PathBuf, process::Command};

struct Build(PathBuf);
impl Drop for Build {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Build {
    fn run(&self, cmd: &mut Command) {
        let result = cmd.current_dir(&self.0).output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    fn emit(&self, name: &str, ir: &str) {
        fs::write(self.0.join(format!("{name}.ll")), ir).unwrap();
        self.run(Command::new(env!("CARGO_BIN_EXE_remelt")).args([
            "emit",
            &format!("{name}.ll"),
            "--opt",
            "-o",
            &format!("{name}.rs"),
        ]));
    }
}

const SCALAR: &str = r#"
define i8 @constant() {
  ret i8 -1
}
define i3 @narrow(i3 %x, i3 %y) {
  %q = udiv i3 %x, %y
  ret i3 %q
}
define i8 @signed_div(i8 %x, i8 %y) {
  %q = sdiv i8 %x, %y
  ret i8 %q
}
"#;

const DAG: &str = r#"
define i3 @choose(i1 %flag, i3 %x, i3 %y) {
  br i1 %flag, label %divide, label %skip
divide:
  %q = udiv i3 %x, %y
  ret i3 %q
skip:
  ret i3 %x
}
define i32 @zero_args() {
  br label %result
result:
  ret i32 123
}
"#;

#[test]
fn release_entries_match_dynamic_dispatch() {
    let dir = env::temp_dir().join(format!("remelt-entries-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let build = Build(dir);
    build.emit("scalar", SCALAR);
    build.emit("dag", DAG);
    // The DAG keeps indices 3 and 4 even though the first three functions
    // take a different path in the combined module.
    build.emit("mixed", &format!("{SCALAR}{DAG}"));
    fs::write(
        build.0.join("lib.rs"),
        "#![forbid(unsafe_code)]\npub mod scalar;\npub mod dag;\npub mod mixed;\n",
    )
    .unwrap();
    fs::write(
        build.0.join("caller.rs"),
        r#"
#![forbid(unsafe_code)]
use entries::{scalar, dag, mixed};

fn main() {
    assert_eq!(scalar::NAME_0, "constant");
    assert_eq!(scalar::NAME_1, "narrow");
    assert_eq!(scalar::NAME_2, "signed_div");
    assert_eq!(dag::NAME_0, "choose");
    assert_eq!(dag::NAME_1, "zero_args");
    assert_eq!(mixed::NAME_3, dag::NAME_0);
    assert_eq!(mixed::NAME_4, dag::NAME_1);
    for fuel in 0..=3 {
        let c = if fuel >= 1 { Ok(255) } else { Err("out of fuel") };
        let z = if fuel >= 2 { Ok(123) } else { Err("out of fuel") };
        assert_eq!(scalar::entry_0(&[],fuel),c);
        assert_eq!(dag::entry_1(&[],fuel),z);
        assert_eq!(mixed::entry_4(&[],fuel),z);
        assert_eq!(scalar::run("constant",&[],fuel),c.map_err(String::from));
        assert_eq!(mixed::run("constant",&[],fuel),c.map_err(String::from));
        assert_eq!(dag::run("zero_args",&[],fuel),z.map_err(String::from));
        assert_eq!(mixed::run("zero_args",&[],fuel),z.map_err(String::from));
    }
    assert_eq!(scalar::entry_2(&[0x180,0x1ff],2),Err("invalid signed division"));
    assert_eq!(scalar::entry_2(&[0x180,0x102],2),Ok(192));
    for x in (0..=255u64).chain([u64::MAX]) {
        for y in 0..=15u64 {
            let quotient = (x&7).checked_div(y&7).ok_or("division by zero");
            let pair = [x,y];
            assert_eq!(scalar::entry_1(&pair,2),quotient);
            assert_eq!(scalar::entry_1(&pair,1),Err("out of fuel"));
            assert_eq!(scalar::run("narrow",&pair,2),quotient.map_err(String::from));
            assert_eq!(mixed::run("narrow",&pair,2),quotient.map_err(String::from));
            for flag in [u64::MAX-1,u64::MAX] {
                let args=[flag,x,y];
                let (answer,fuel) = if flag&1 == 1 {(quotient,3)} else {(Ok(x&7),2)};
                assert_eq!(dag::entry_0(&args,fuel),answer);
                assert_eq!(mixed::entry_3(&args,fuel),answer);
                assert_eq!(dag::entry_0(&args,fuel-1),Err("out of fuel"));
                assert_eq!(mixed::entry_3(&args,fuel-1),Err("out of fuel"));
                assert_eq!(dag::run("choose",&args,fuel),answer.map_err(String::from));
                assert_eq!(mixed::run("choose",&args,fuel),answer.map_err(String::from));
            }
        }
    }
    // A runtime-selected name must still reach both the fast branch body
    // and the fallback in the mixed module.
    for i in 0..64 {
        let (name, args, expected): (&str, &[u64], _) = match std::hint::black_box(i % 4) {
            0 => ("choose", &[1,6,2], Ok(3)),
            1 => ("narrow", &[6,2], Ok(3)),
            2 => ("choose", &[1,6], Err("argument count".to_owned())),
            _ => ("missing", &[], Err("unknown function".to_owned())),
        };
        assert_eq!(mixed::run(name,args,3), expected);
    }
    assert!(scalar::run("constant",&[1],100).is_err());
    assert!(dag::run("choose",&[0,1],100).is_err());
    assert!(mixed::run("choose",&[1,2,3,4],100).is_err());
}
"#,
    )
    .unwrap();
    let rustc = || {
        let mut cmd = Command::new("rustc");
        cmd.args(["--edition=2024", "-Dwarnings", "-Funsafe-code", "-O"]);
        if cfg!(target_os = "linux") {
            cmd.args(["-C", "link-arg=-fuse-ld=mold"]);
        }
        cmd
    };
    build.run(rustc().args([
        "--crate-name=entries",
        "--crate-type=rlib",
        "lib.rs",
        "-o",
        "libentries.rlib",
    ]));
    let exe = build.0.join(format!("caller{}", env::consts::EXE_SUFFIX));
    build.run(
        rustc()
            .args(["caller.rs", "--extern", "entries=libentries.rlib", "-o"])
            .arg(&exe),
    );
    build.run(&mut Command::new(exe));
}
