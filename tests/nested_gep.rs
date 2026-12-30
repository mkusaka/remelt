#![forbid(unsafe_code)]
use remelt::{codegen, interpreter, parser};
use std::{env, fs, process::Command};

const IR: &str = r#"
target datalayout = "e-p:64:64-i64:64"
%cell = type { i16, i32, i8 }
define i32 @crc(ptr %base, i64 %row, i64 %column) {
  %address = getelementptr inbounds [8 x [256 x i32]], ptr %base, i64 0, i64 %row, i64 %column
  %v = load i32, ptr %address
  ret i32 %v
}
define i32 @record(ptr %base, i64 %page, i32 %row, i16 %column) {
  %address = getelementptr [2 x [3 x %cell]], ptr %base, i64 %page, i32 %row, i16 %column, i32 1
  %v = load i32, ptr %address
  ret i32 %v
}
define i32 @partial(ptr %base) {
  %row = getelementptr [2 x [3 x [4 x i32]]], ptr %base, i64 0, i32 1, i16 2
  %v = load i32, ptr %row
  ret i32 %v
}
define i32 @flat(ptr %base) {
  %p = getelementptr [3 x %cell], ptr %base, i32 1, i16 -1, i32 1
  %v = load i32, ptr %p
  ret i32 %v
}
"#;

#[test]
fn nested_array_offsets_match_padded_layout_and_signed_indices() {
    let module = parser::parse(IR).unwrap();
    let mut source = codegen::generate(&module).unwrap();
    source.push_str("fn main(){ let mut data=vec![0u8;8192];\n");
    let mut data = vec![0u8; 8192];
    for (name, args, offset) in [
        ("crc", vec![7, 255], 8188),
        ("crc", vec![1, u64::MAX], 1020),
        // Twelve-byte record including tail padding, second field at byte four.
        ("record", vec![1, 1, 2], 136),
        ("record", vec![1, 0, 65535], 64),
        ("partial", vec![], 80),
        ("flat", vec![], 28),
    ] {
        let expected = 0x1234_0000u32 + offset as u32;
        data[offset..offset + 4].copy_from_slice(&expected.to_le_bytes());
        let result = interpreter::run_with_buffer(&module, name, &mut data, &args, 20000);
        assert_eq!(result, Ok(u64::from(expected)), "{name} {args:?}");
        source.push_str(&format!("data[{offset}..][..4].copy_from_slice(&{expected}u32.to_le_bytes()); assert_eq!(run_with_buffer({name:?},&mut data,&{args:?},20000),Ok({expected}));\n"));
    }
    for (row, error) in [(8, "out of bounds"), (i64::MAX as u64, "offset overflow")] {
        let result = interpreter::run_with_buffer(&module, "crc", &mut data, &[row, 0], 20000);
        assert_eq!(result, Err(error.into()));
        source.push_str(&format!("assert_eq!(run_with_buffer(\"crc\",&mut data,&[{row},0],20000),Err({error:?}.into()));\n"));
    }
    source.push('}');
    let temp = env::temp_dir().join(format!("remelt-gep-{}", std::process::id()));
    fs::create_dir(&temp).unwrap();
    fs::write(temp.join("probe.rs"), source).unwrap();
    let mut cmd = Command::new("rustc");
    if cfg!(target_os = "linux") {
        cmd.args(["-C", "link-arg=-fuse-ld=mold"]);
    }
    assert!(
        cmd.current_dir(&temp)
            .args(["--edition=2024", "-Dwarnings", "probe.rs"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new(temp.join(format!("probe{}", env::consts::EXE_SUFFIX)))
            .status()
            .unwrap()
            .success()
    );
    fs::remove_dir_all(temp).unwrap();
}

#[test]
fn reject_invalid_array_paths_and_unbounded_layouts() {
    for (shape, indices) in [
        ("[8 x [256 x i32]]", "i64 0, i64 1, i32 2, i64 3"),
        ("[8 x [256 x i32]]", "i64 0, float 1.0, i32 2"),
        ("[8 x [256 x i32]", "i64 0"),
        ("[16777216 x [2 x i8]]", "i64 0"),
        ("[18446744073709551615 x [2 x i8]]", "i64 0"),
    ] {
        let ir = format!(
            "define ptr @bad(ptr %p) {{\n %q = getelementptr {shape}, ptr %p, {indices}\n ret ptr %q\n}}\n"
        );
        assert!(parser::parse(&ir).is_err(), "{ir}");
    }
    let shape = format!("{}i8{}", "[1 x ".repeat(17), "]".repeat(17));
    let ir = format!(
        "define ptr @deep(ptr %p) {{\n %q = getelementptr {shape}, ptr %p, i64 0\n ret ptr %q\n}}\n"
    );
    assert!(parser::parse(&ir).is_err());
}

#[test]
fn global_address_in_integer_constant_uses_the_guest_token() {
    let ir = r#"
@data = private constant [4 x i8] c"abc\00"
define i1 @check() {
  %ptr = getelementptr i8, ptr @data, i64 2
  %actual = ptrtoint ptr %ptr to i64
  %ok = icmp eq i64 %actual, ptrtoint (ptr getelementptr inbounds (i8, ptr @data, i64 2) to i64)
  %base = sub i64 %actual, ptrtoint (ptr @data to i64)
  %diff = icmp eq i64 %base, 2
  %both = and i1 %ok, %diff
  ret i1 %both
}
"#;
    let mut m = parser::parse(ir).unwrap();
    for _ in 0..2 {
        assert_eq!(interpreter::run(&m, "check", &[], 100), Ok(1));
        codegen::generate(&m).unwrap();
        remelt::opt::fold(&mut m);
    }
    for bad in [
        ir.replace("ptr @data to", "ptr @unknown to"),
        ir.replace("ptr @data to", "ptr %ptr to"),
        ir.replace("ptr @data to i64", "ptr @data to i32"),
        ir.replace("i64 2) to", "i64 2147483648) to"),
    ] {
        assert!(parser::parse(&bad).is_err());
    }
}
