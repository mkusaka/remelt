#![forbid(unsafe_code)]
use std::{env, fs, process::Command};
const BIN: &str = env!("CARGO_BIN_EXE_remelt");
#[test]
fn bitcode_roundtrip_and_no_clobber() {
    let dir = env::temp_dir().join(format!("remelt-cli-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let bc = dir.join("loop.bc");
    let rs = dir.join("loop.rs");
    assert!(
        Command::new("llvm-as")
            .args(["examples/triangular.ll", "-o"])
            .arg(&bc)
            .status()
            .unwrap()
            .success()
    );
    let result = Command::new(BIN)
        .arg("run")
        .arg(&bc)
        .args(["--opt", "--", "triangular", "100"])
        .output()
        .unwrap();
    assert!(result.status.success());
    assert_eq!(result.stdout, b"5050\n");
    let mut cmd = Command::new(BIN);
    cmd.arg(&bc).arg("-o").arg(&rs);
    assert!(cmd.status().unwrap().success());
    let source = fs::read_to_string(&rs).unwrap();
    assert!(source.contains("#![forbid(unsafe_code)]"));
    assert!(!source.contains(&*dir.to_string_lossy()));
    assert!(!cmd.output().unwrap().status.success());
    assert_eq!(source, fs::read_to_string(rs).unwrap());
    fs::remove_dir_all(dir).unwrap();
}
#[test]
fn exhaustion_fails_closed() {
    let result = Command::new(BIN)
        .args([
            "run",
            "examples/triangular.ll",
            "--fuel",
            "3",
            "--",
            "triangular",
            "9",
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert_eq!(result.stderr, b"remelt: out of fuel\n");
}
