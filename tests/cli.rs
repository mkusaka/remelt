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

#[test]
fn cross_module_linking_resolves_direct_calls() {
    let dir = env::temp_dir().join(format!("remelt-link-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("driver.ll");
    fs::write(&path,"declare i64 @triangular(i64)\ndefine i64 @main() {\n %x = call i64 @triangular(i64 10)\n ret i64 %x\n}\n").unwrap();
    let result = Command::new(BIN)
        .arg("run")
        .arg(path)
        .args(["--link", "examples/triangular.ll"])
        .output()
        .unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(result.stdout, b"55\n");
    assert!(result.status.success());
}

#[test]
fn generated_crate_builds_offline_and_refuses_overwrite() {
    let root = env::temp_dir().join(format!("remelt-crate-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let dir = root.join("output with spaces");
    // A surrounding manifest must not become part of the generated package.
    fs::write(root.join("Cargo.toml"), "[workspace]\n").unwrap();
    let mut emit = Command::new(BIN);
    emit.args([
        "emit",
        "examples/triangular.ll",
        "--opt",
        "--emit",
        "crate",
        "-o",
    ])
    .arg(&dir);
    let result = emit.output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(result.stdout.is_empty());
    let manifest = fs::read_to_string(dir.join("Cargo.toml")).unwrap();
    assert!(manifest.contains("name = \"remelt_generated\""));
    assert!(manifest.contains("publish = false"));
    assert!(!manifest.contains("dependencies"));
    let source = fs::read_to_string(dir.join("src/lib.rs")).unwrap();
    let plain = Command::new(BIN)
        .args(["examples/triangular.ll", "--emit", "rust", "--opt"])
        .output()
        .unwrap();
    assert!(plain.status.success());
    assert_eq!(plain.stdout, source.as_bytes());
    assert!(source.contains("#![forbid(unsafe_code)]"));
    for text in [&manifest, &source] {
        assert!(!text.contains(&*root.to_string_lossy()));
    }
    fs::create_dir(dir.join("tests")).unwrap();
    fs::write(
        dir.join("tests/api.rs"),
        r#"#![forbid(unsafe_code)]
#[test]
fn library_api(){
    assert_eq!(remelt_generated::run("triangular", &[10], 1000), Ok(55));
}
"#,
    )
    .unwrap();
    let built = Command::new("cargo")
        .current_dir(&dir)
        .env("CARGO_TARGET_DIR", dir.join("target"))
        .args(["test", "--offline", "--test", "api"])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    fs::write(dir.join("src/lib.rs"), "keep").unwrap();
    assert!(!emit.output().unwrap().status.success());
    assert_eq!(fs::read_to_string(dir.join("src/lib.rs")).unwrap(), "keep");
    assert_eq!(
        fs::read_to_string(dir.join("Cargo.toml")).unwrap(),
        manifest
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn bad_emission_flags_fail_before_creating_output() {
    let path = env::temp_dir().join(format!("remelt-invalid-{}", std::process::id()));
    let missing = Command::new(BIN)
        .args(["examples/triangular.ll", "--emit", "crate"])
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(missing.stdout.is_empty());
    for flags in [
        &["--emit", "unknown"][..],
        &["--emit", "crate", "--emit", "rust"],
    ] {
        let result = Command::new(BIN)
            .arg("examples/triangular.ll")
            .args(flags)
            .arg("-o")
            .arg(&path)
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(!path.exists());
    }
}

#[test]
fn verify_checks_a_concrete_execution() {
    let out = Command::new(BIN)
        .args([
            "verify",
            "examples/triangular.ll",
            "--opt",
            "--",
            "triangular",
            "100",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, b"5050\n");
    let err = Command::new(BIN)
        .args([
            "verify",
            "examples/triangular.ll",
            "--fuel",
            "0",
            "--",
            "triangular",
            "1",
        ])
        .output()
        .unwrap();
    assert!(!err.status.success());
    assert_eq!(err.stderr, b"remelt: out of fuel\n");
}

#[test]
fn version_uses_package_metadata() {
    for option in ["-V", "--version"] {
        let result = Command::new(BIN).arg(option).output().unwrap();
        assert!(result.status.success());
        assert_eq!(
            result.stdout,
            concat!("remelt ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
        );
    }
}

#[test]
fn check_output_matches_bytes_without_creating_or_replacing_files() {
    let dir = env::temp_dir().join(format!("remelt-compare-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("existing output.rs");
    let emit = || {
        let mut command = Command::new(BIN);
        command.args(["emit", "examples/triangular.ll", "--opt"]);
        command
    };
    let compare = || emit().arg("--check-output").arg(&path).output().unwrap();
    assert!(!compare().status.success());
    assert!(!path.exists());
    assert!(
        emit()
            .arg("-o")
            .arg(&path)
            .output()
            .unwrap()
            .status
            .success()
    );
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let result = compare();
    assert!(result.status.success());
    assert!(result.stdout.is_empty() && result.stderr.is_empty());
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);
    let mut stale = fs::read(&path).unwrap();
    *stale.last_mut().unwrap() = 0xff;
    for _ in 0..2 {
        fs::write(&path, &stale).unwrap();
        let err = compare();
        assert!(!err.status.success());
        assert!(err.stdout.is_empty());
        assert_eq!(err.stderr, b"remelt: generated Rust differs from output\n");
        assert_eq!(fs::read(&path).unwrap(), stale);
        stale.push(0);
    }
    let extra = dir.join("unexpected");
    for flag in ["-o", "--check-output", "--emit"] {
        let mut cmd = emit();
        cmd.arg("--check-output").arg(&extra).arg(flag);
        if flag == "--emit" {
            cmd.arg("crate");
        } else {
            cmd.arg(&path);
        }
        assert!(!cmd.output().unwrap().status.success());
        assert!(!extra.exists());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn binary_calls_compare_results_and_commit_once() {
    let dir = env::temp_dir().join(format!("remelt-verify-bytes-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("change.ll"),
        r#"
define i8 @swap(ptr %p, i8 %n) {
  %x = load i8, ptr %p
  store i8 %n, ptr %p
  ret i8 %x
}
"#,
    )
    .unwrap();
    fs::write(dir.join("input.bin"), [252, 0, 3, 255]).unwrap();
    let run = |mode: &str, args: &[&str]| {
        Command::new(BIN)
            .current_dir(&dir)
            .args([mode, "change.ll"])
            .args(args)
            .output()
            .unwrap()
    };
    for mode in ["run", "verify"] {
        let out = format!("{mode}.bin");
        let args = [
            "--opt",
            "--buffer",
            "input.bin",
            "--buffer-out",
            &out,
            "--",
            "swap",
            "135",
        ];
        let result = run(mode, &args);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(result.stdout, b"252\n");
        assert_eq!(fs::read(dir.join(&out)).unwrap(), [135, 0, 3, 255]);
        assert_eq!(fs::read(dir.join("input.bin")).unwrap(), [252, 0, 3, 255]);
        fs::write(dir.join(&out), b"keep").unwrap();
        assert!(!run(mode, &args).status.success());
        assert_eq!(fs::read(dir.join(&out)).unwrap(), b"keep");
        assert!(
            !run(
                mode,
                &[
                    "--fuel",
                    "7",
                    "--buffer",
                    "input.bin",
                    "--buffer-out",
                    "trap",
                    "--",
                    "swap",
                    "0"
                ]
            )
            .status
            .success()
        );
        assert!(!dir.join("trap").exists());
    }
    let old = dir.join("oversize");
    fs::File::create(old)
        .unwrap()
        .set_len(16 * 1024 * 1024 + 1)
        .unwrap();
    for args in [
        &["--buffer", "oversize"][..],
        &["--buffer-out", "no-input"],
        &["--buffer", "."],
    ] {
        assert!(!run("run", args).status.success());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn binary_verification_preserves_scalar_argument_order() {
    let dir = env::temp_dir().join(format!("remelt-index-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("probe.ll"),
        r#"
define i8 @probe(i8 %a, ptr %p, i8 %b) {
   %x = load i8, ptr %p
   %sum = add i8 %x, %a
   store i8 %b, ptr %p
   ret i8 %sum
}
"#,
    )
    .unwrap();
    fs::write(dir.join("source"), [45]).unwrap();
    let run = |i: &str| {
        Command::new(BIN)
            .current_dir(&dir)
            .args([
                "verify",
                "probe.ll",
                "--opt",
                "--buffer-index",
                i,
                "--buffer",
                "source",
                "--buffer-out",
                "result",
                "--",
                "probe",
                "7",
                "19",
            ])
            .output()
            .unwrap()
    };
    for i in ["-1", "3", "99999999"] {
        assert!(!run(i).status.success());
        assert!(!dir.join("result").exists());
    }
    let out = run("1");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, b"52\n");
    assert_eq!(fs::read(dir.join("result")).unwrap(), [19]);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn zero_malloc_is_explicit_and_does_not_change_stack_reads() {
    let dir = env::temp_dir().join(format!("remelt-init-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let ll = dir.join("choice.ll");
    fs::write(
        &ll,
        r#"
target triple = "x86_64-pc-linux-gnu"
declare ptr @malloc(i64)
declare void @free(ptr)
define i32 @heap_read() {
  %p = call ptr @malloc(i64 4)
  %v = load i32, ptr %p
  call void @free(ptr %p)
  ret i32 %v
}
define i32 @stack_read() {
  %p = alloca i32
  %v = load i32, ptr %p
  ret i32 %v
}
"#,
    )
    .unwrap();
    let execute = |mode: &str, flags: &[&str], name: &str| {
        Command::new(BIN)
            .arg(mode)
            .arg(&ll)
            .args(flags)
            .args(["--", name])
            .output()
            .unwrap()
    };
    for (flags, name) in [
        (&[][..], "heap_read"),
        (&["--opt"][..], "heap_read"),
        (&["--zero-malloc"][..], "stack_read"),
    ] {
        let out = execute("run", flags, name);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("uninitialized byte"),
            "{out:?}"
        );
    }
    let out = execute("run", &["--zero-malloc"], "heap_read");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"0\n");
    let out = execute("verify", &["--zero-malloc", "--opt"], "heap_read");
    assert!(out.status.success(), "{out:?}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn linked_guest_global_requires_explicit_ownership() {
    let dir = env::temp_dir().join(format!("remelt-state-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let body = "@total = external global i32\ndefine i32 @tick() {\n%n = load i32, ptr @total\n%r = add i32 %n, 1\nstore i32 %r, ptr @total\nret i32 %r\n}\n";
    fs::write(dir.join("client.ll"), body).unwrap();
    fs::write(
        dir.join("state.ll"),
        "@total = dso_local global i32 40, align 4\n",
    )
    .unwrap();
    for options in [
        &[][..],
        &["--guest-global", "missing"],
        &["--guest-global", "total", "--guest-global", "total"],
        &["--guest-global", "total", "--guest-global", "missing"],
        &["--guest-global", "total"],
    ] {
        let output = Command::new(BIN)
            .current_dir(&dir)
            .args(["run", "client.ll", "--link", "state.ll"])
            .args(options)
            .args(["--", "tick"])
            .output()
            .unwrap();
        if options == ["--guest-global", "total"] {
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(output.stdout, b"41\n");
        } else {
            assert!(!output.status.success());
        }
    }
    fs::remove_dir_all(dir).unwrap();
    let parse = |spec: &str| {
        remelt::parser::parse_with_guest_globals(
            &body.replace("external global i32", spec),
            &["total"],
        )
    };
    for invalid in [
        "external global i32",
        "internal global i32 8",
        "dso_local constant i32 8",
        "weak global i32 8",
        "thread_local global i32 8",
    ] {
        assert!(parse(invalid).is_err(), "{invalid}");
    }
    let m = parse("global i32 40").unwrap();
    let mut first = remelt::interpreter::Instance::new(&m);
    let mut second = remelt::interpreter::Instance::new(&m);
    assert_eq!(first.run("tick", &[], 100), Ok(41));
    assert_eq!(first.run("tick", &[], 100), Ok(42));
    assert_eq!(second.run("tick", &[], 100), Ok(41));
}

#[test]
fn option_conflicts_fail_before_creating_outputs() {
    let dir = env::temp_dir().join(format!("remelt-options-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("input.ll"),
        "define i32 @main() {\n ret i32 7\n}\n",
    )
    .unwrap();
    for options in [
        &["emit", "input.ll", "-o", "first", "-o", "second"][..],
        &[
            "emit",
            "input.ll",
            "-o",
            "first",
            "--check-output",
            "second",
        ],
        &[
            "emit", "input.ll", "--emit", "rust", "--emit", "rust", "-o", "first",
        ],
        &["run", "input.ll", "--buffer-index", "0"],
        &["run", "input.ll", "--buffer", "a", "--buffer", "b"],
        &[
            "run",
            "input.ll",
            "--buffer-index",
            "1",
            "--buffer-index",
            "2",
        ],
        &[
            "run",
            "input.ll",
            "--buffer-out",
            "first",
            "--buffer-out",
            "second",
        ],
        &["emit", "input.ll", "--check-output", "."],
        &["run", "input.ll", "--link", "."],
    ] {
        let out = Command::new(BIN)
            .current_dir(&dir)
            .args(options)
            .output()
            .unwrap();
        assert!(
            !out.status.success() && out.stdout.is_empty(),
            "{options:?}"
        );
        for name in ["first", "second"] {
            assert!(!dir.join(name).exists());
        }
    }
    let too_many = Command::new(BIN)
        .current_dir(&dir)
        .args(["check", "input.ll"])
        .args((0..128).flat_map(|_| ["--link", "input.ll"]))
        .output()
        .unwrap();
    assert!(!too_many.status.success());
    assert_eq!(too_many.stderr, b"remelt: too many input modules\n");
    fs::File::create(dir.join("large"))
        .unwrap()
        .set_len(16 * 1024 * 1024 + 1)
        .unwrap();
    for (args, reason) in [
        (&["check", "large"][..], "module too large"),
        (
            &["run", "input.ll", "--buffer", "large"],
            "buffer too large",
        ),
        (
            &["check", "input.ll", "--link", "large"],
            "linked inputs too large",
        ),
    ] {
        let out = Command::new(BIN)
            .current_dir(&dir)
            .args(args)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert_eq!(out.stderr, format!("remelt: {reason}\n").as_bytes());
    }
    fs::remove_dir_all(dir).unwrap();
}
