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
    let body = optimized_consumer(
        "get_byte",
        &code,
        r#"
#![forbid(unsafe_code)]
#[inline(never)]
pub fn get_byte(input:&[u8;128],index:u8)->u8 {
    borrowed::buffer_0(input,&[u64::from(index & 127)],259).unwrap_or(0) as u8
}
"#,
    );
    assert_eq!(body.matches(" load i8,").count(), 1, "{body}");
    assert_eq!(body.matches(" load ").count(), 1, "{body}");
    let body = optimized_consumer(
        "named_byte",
        &code,
        r#"
#![forbid(unsafe_code)]
#[inline(never)]
pub fn named_byte(input:&mut [u8;128],index:u8)->u8 {
    borrowed::run_with_buffer("byte",input,&[u64::from(index & 127)],259).unwrap_or(0) as u8
}
"#,
    );
    assert_eq!(body.matches(" load i8,").count(), 1, "{body}");
    assert_eq!(body.matches(" load ").count(), 1, "{body}");
}

#[test]
fn positional_lookup_erases_argument_reordering() {
    let module = parse(
        r#"
define i8 @lookup(i64 %index, ptr %base) {
  %p = getelementptr i8, ptr %base, i64 %index
  %v = load i8, ptr %p
  ret i8 %v
}
"#,
    )
    .unwrap();
    let code = generate(&module).unwrap();
    let body = optimized_consumer(
        "indexed",
        &code,
        r#"
#![forbid(unsafe_code)]
#[inline(never)]
pub fn indexed(input:&[u8;128],index:u8)->u8 {
    borrowed::buffer_at_0::<1>(input,&[u64::from(index & 127)],259).unwrap_or(0) as u8
}
"#,
    );
    assert_eq!(body.matches(" load i8,").count(), 1, "{body}");
    assert_eq!(body.matches(" load ").count(), 1, "{body}");
}

#[test]
fn promoted_fields_erase_storage_and_dispatch() {
    let mut module = parse(include_str!("fields.ll")).unwrap();
    remelt::opt::fold(&mut module);
    assert_eq!(remelt::opt::promote(&mut module), 10);
    remelt::opt::narrow_unsigned(&mut module);
    let code = generate(&module).unwrap();
    assert!(!code.contains("struct Machine"));
    let body = optimized_consumer(
        "fields",
        &code,
        r#"
#![forbid(unsafe_code)]
#[inline(never)]
pub fn fields(x:u16,y:u16)->u16 {
    borrowed::entry_0(&[x.into(),y.into()],13).unwrap() as u16
}
"#,
    );
    for needle in [" xor i16 ", " add i16 ", " ret i16 "] {
        assert_eq!(body.matches(needle).count(), 1, "{body}");
    }
    assert!(!body.contains(" load "), "{body}");
}

fn optimized_consumer(name: &str, code: &str, consumer: &str) -> String {
    let dir = env::temp_dir().join(format!("remelt-{name}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("borrowed.rs"), code).unwrap();
    fs::write(dir.join("consumer.rs"), consumer).unwrap();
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
        .split_once(&format!("; consumer::{name}\n"))
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0;
    // LLVM can reform an ordered intrinsic from the four scalar additions.
    let checked = body.replace(" call float @llvm.vector.reduce.fadd.v4f32(", " reduction(");
    for needle in [
        " call ", " invoke ", " store ", " alloca ", " br ", " switch ",
    ] {
        assert!(!checked.contains(needle), "{body}");
    }
    body.to_owned()
}

#[test]
fn ordered_sum_keeps_four_additions_without_dispatch() {
    let module = parse(
        r#"
define float @sum(float %seed) {
  %v = call float @llvm.vector.reduce.fadd.v4f32(float %seed, <4 x float> <float 1.0, float -16777216.0, float 1.0, float 2.0>)
  ret float %v
}
"#,
    )
    .unwrap();
    let body = optimized_consumer(
        "ordered_sum",
        &generate(&module).unwrap(),
        r#"
#![forbid(unsafe_code)]
#[inline(never)]
pub fn ordered_sum(x:f32)->f32 {
    f32::from_bits(borrowed::entry_0(&[x.to_bits().into()],5).unwrap_or_default() as u32)
}
"#,
    );
    let additions = body.matches(" fadd float ").count();
    let reductions = body.matches("@llvm.vector.reduce.fadd.v4f32(").count();
    assert_eq!(additions + 4 * reductions, 4, "{body}");
    assert!(!body.contains(" load "), "{body}");
}
