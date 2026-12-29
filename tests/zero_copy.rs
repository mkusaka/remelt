#![forbid(unsafe_code)]

use remelt::{codegen::generate, parser::parse};
use std::{env, fs, process::Command};

// Cross-crate inlining is part of this check. A successful one-byte fetch
// from a known-length buffer must not pull in the general machine.
#[test]
fn immutable_entry_lowers_to_a_single_load() {
    let module = parse(
        r#"
define i8 @byte(ptr %base, i64 %index) {
  %p = getelementptr i8, ptr %base, i64 %index
  %v = load i8, ptr %p
  ret i8 %v
}
"#,
    )
    .unwrap();
    let code = generate(&module).unwrap();
    let dir = env::temp_dir().join(format!("remelt-borrowed-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("borrowed.rs"), code).unwrap();
    fs::write(
        dir.join("consumer.rs"),
        r#"
#![forbid(unsafe_code)]
#[inline(never)]
pub fn get_byte(input:&[u8;128],index:u8)->u8 {
    borrowed::buffer_0(input,&[u64::from(index & 127)],259).unwrap_or(0) as u8
}
"#,
    )
    .unwrap();
    for args in [
        &["borrowed.rs"][..],
        &[
            "--extern",
            "borrowed=libborrowed.rlib",
            "--emit=llvm-ir",
            "consumer.rs",
        ],
    ] {
        assert!(
            Command::new("rustc")
                .current_dir(&dir)
                .args(["--edition=2024", "--crate-type=lib", "-Dwarnings", "-O"])
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let ir = fs::read_to_string(dir.join("consumer.ll")).unwrap();
    fs::remove_dir_all(dir).unwrap();
    let body = ir
        .split_once("; consumer::get_byte\n")
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0;
    assert_eq!(body.matches(" load i8,").count(), 1, "{body}");
    assert_eq!(body.matches(" load ").count(), 1, "{body}");
    for needle in [
        " call ", " invoke ", " store ", " alloca ", " br ", " switch ",
    ] {
        assert!(!body.contains(needle), "{body}");
    }
}
