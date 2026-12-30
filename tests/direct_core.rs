#![forbid(unsafe_code)]
use remelt::{codegen::generate_core, parser::parse};
use std::{env, fs, process::Command};

#[test]
fn selected_entries_keep_fuel_and_borrowed_bounds() {
    let module = parse(
        "define i8 @divide(i8 %x, i8 %y) {
 %v = udiv i8 %x, %y
 ret i8 %v
}
define i8 @load(i64 %offset, ptr %p) {
 %a = getelementptr i8, ptr %p, i64 %offset
 %v = load i8, ptr %a
 ret i8 %v
}",
    )
    .unwrap();
    let dir = env::temp_dir().join(format!("remelt-core-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for (name, checks) in [
        (
            "divide",
            r#"
assert_eq!(NAME_0,"divide");
assert_eq!(entry_0(&[233,2],2),Ok(116));
assert_eq!(entry_0(&[233,0],2),Err("division by zero"));
assert_eq!(entry_0(&[233,0],0),Err("out of fuel"));
"#,
        ),
        (
            "load",
            r#"
assert_eq!(BUFFER_NAME_0,"load");
let b=&[71,83];
assert_eq!(buffer_at_0::<1>(b,&[1],7),Ok(83));
assert_eq!(buffer_at_0::<1>(b,&[1],6),Err("out of fuel"));
assert_eq!(buffer_at_0::<1>(b,&[2],6),Err("out of bounds"));
assert_eq!(buffer_at_0::<2>(b,&[1],7),Err("argument count"));
"#,
        ),
    ] {
        let mut source = generate_core(&module, name).unwrap();
        assert!(source.starts_with("#![no_std]"));
        assert!(!source.contains("extern crate std"));
        source.push_str(&format!("#[test] fn check() {{ {checks} }}"));
        fs::write(dir.join("kernel.rs"), source).unwrap();
        let mut cmd = Command::new("rustc");
        cmd.current_dir(&dir).args([
            "--edition=2024",
            "-Funsafe-code",
            "-Dwarnings",
            "--test",
            "kernel.rs",
        ]);
        if cfg!(target_os = "linux") {
            cmd.args(["-C", "link-arg=-fuse-ld=mold"]);
        }
        assert!(cmd.status().unwrap().success());
        assert!(
            Command::new(dir.join(format!("kernel{}", env::consts::EXE_SUFFIX)))
                .status()
                .unwrap()
                .success()
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reject_entries_requiring_non_core_services() {
    for ir in [
        "define i8 @f(ptr %p) {\n store i8 7, ptr %p\n ret i8 7\n}",
        "define i8 @f() {\n %p = alloca i8\n ret i8 7\n}",
        "define i32 @f(float %x) {\n %v = fptosi float %x to i32\n ret i32 %v\n}",
    ] {
        let module = parse(ir).unwrap();
        assert!(generate_core(&module, "f").is_err());
        assert_eq!(
            generate_core(&module, "absent").unwrap_err(),
            "unknown function"
        );
    }
}

#[test]
fn reject_global_state_even_when_an_entry_is_pure() {
    for storage in [
        "private constant [1 x i32] zeroinitializer",
        "internal global i32 40",
    ] {
        let ir = format!("@g = {storage}, align 4\ndefine i32 @f() {{\n ret i32 7\n}}");
        let module = parse(&ir).unwrap();
        assert_eq!(
            generate_core(&module, "f").unwrap_err(),
            "core entry requires a global-free module"
        );
    }
}
