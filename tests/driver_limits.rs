#![forbid(unsafe_code)]
use std::{fs, path::PathBuf, process::Command};

const BIN: &str = env!("CARGO_BIN_EXE_remelt");

fn rejected(command: &mut Command, message: &str) {
    let result = command.output().unwrap();
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    let error = String::from_utf8(result.stderr).unwrap();
    assert!(error.starts_with(&format!("remelt: {message}")), "{error}");
}

#[test]
fn repeated_options_fail_before_opening_the_input() {
    for (mode, flag, value) in [
        ("emit", "-o", "out"),
        ("emit", "--check-output", "out"),
        ("emit", "--emit", "rust"),
        ("run", "--buffer", "bytes"),
        ("run", "--buffer-index", "0"),
        ("verify", "--buffer-out", "out"),
    ] {
        rejected(
            Command::new(BIN).args([mode, "missing.ll", flag, value, flag, value]),
            "remelt [check",
        );
    }
    rejected(
        Command::new(BIN).args(["run", "missing.ll", "--buffer-index", "0"]),
        "--buffer-index requires --buffer",
    );
}

struct Scratch(PathBuf);
impl Scratch {
    fn new(label: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("remelt-driver-{label}-{}", std::process::id()));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&root).unwrap();
        let dir = Self(root);
        fs::write(
            dir.0.join("input.ll"),
            "define i8 @main(ptr %p) {\nstore i8 42, ptr %p\nret i8 7\n}",
        )
        .unwrap();
        dir
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn output_comparison_requires_a_regular_file() {
    let dir = Scratch::new("compare");
    rejected(
        Command::new(BIN)
            .current_dir(&dir.0)
            .args(["emit", "input.ll", "--check-output", "."]),
        "expected regular output file",
    );
}

#[cfg(unix)]
#[test]
fn verification_failures_never_publish_the_staged_buffer() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Scratch::new("verify");
    let scratch = dir.0.join("scratch");
    fs::create_dir(&scratch).unwrap();
    fs::write(dir.0.join("input.bin"), [13]).unwrap();
    let compiler = dir.0.join("rustc");
    let mut cmd = Command::new(BIN);
    cmd.current_dir(&dir.0)
        .env("PATH", &dir.0)
        .env("TMPDIR", &scratch)
        .args([
            "verify",
            "input.ll",
            "--buffer",
            "input.bin",
            "--buffer-out",
            "out.bin",
        ]);
    // Simulate a failed build, then a successful build producing a failing probe.
    for (script, message) in [
        ("exit 1", "generated program failed to compile"),
        (
            r#"for output do :; done
printf '%s\n' '#!/bin/sh' 'exit 1' > "$output"
command -p chmod 700 "$output""#,
            "generated program failed or returned a different result",
        ),
    ] {
        fs::write(&compiler, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&compiler, fs::Permissions::from_mode(0o700)).unwrap();
        rejected(&mut cmd, message);
        assert!(!dir.0.join("out.bin").exists());
        assert_eq!(fs::read(dir.0.join("input.bin")).unwrap(), [13]);
        assert_eq!(fs::read_dir(&scratch).unwrap().count(), 0);
    }
}
