#![forbid(unsafe_code)]

//! Each offset must refer to the same staging allocation. Both engines are
//! checked against explicit values and whole-slice outcomes, including traps.
use remelt::{
    codegen, interpreter,
    interpreter::RegionArg::{self, Null, Offset, Scalar},
    parser,
};
use std::{env, fmt::Write, fs, path::PathBuf, process::Command};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

type Check<'a> = dyn FnMut(&[u8], &[RegionArg], u64, Result<u64, &str>, &[u8]) + 'a;

fn exercise<const POINTER: bool>(label: &str, ir: &str, cases: impl FnOnce(&mut Check<'_>)) {
    let module = parser::parse(ir).unwrap();
    let mut source = codegen::generate(&module).unwrap();
    let invoke = if POINTER {
        source.push_str("\nuse run_with_region_pointer as invoke;\n");
        interpreter::run_with_region_pointer
    } else {
        source.push_str("\nuse run_with_region as invoke;\n");
        interpreter::run_with_region
    };
    source.push_str(
        r#"
fn main() {
    use RegionArg::*;
    fn check(input:&[u8], args:&[RegionArg], fuel:u64, result:Result<u64,&str>, expected:&[u8]) {
        let mut bytes = input.to_vec();
        assert_eq!(invoke("probe", &mut bytes, args, fuel), result.map_err(String::from));
        assert_eq!(bytes.as_slice(), expected);
    }
"#,
    );
    for (fuel, error) in [(0, "out of fuel"), (1, "region offset")] {
        let error = if module.functions.iter().all(|f| f.variadic) {
            "unknown function"
        } else {
            error
        };
        let mut byte = [17];
        let actual = invoke(&module, "missing", &mut byte, &[Offset(2)], fuel);
        assert_eq!(actual, Err(error.into()));
        assert_eq!(byte, [17]);
        writeln!(
            source,
            r#"let mut byte = [17];
            assert_eq!(invoke("missing", &mut byte, &[Offset(2)], {fuel}), Err({error:?}.into()));
            assert_eq!(byte, [17]);"#
        )
        .unwrap();
    }
    cases(&mut |input, args, fuel, result, expected| {
        let mut bytes = input.to_vec();
        assert_eq!(
            invoke(&module, "probe", &mut bytes, args, fuel),
            result.map_err(String::from)
        );
        assert_eq!(bytes, expected);
        let fields = if args.len() > 17 && args.iter().all(|arg| *arg == args[0]) {
            format!("vec![{:?}; {}]", args[0], args.len())
        } else {
            format!("{args:?}")
        };
        writeln!(
            source,
            "check(&{input:?}, &{fields}, {fuel}, {result:?}, &{expected:?});"
        )
        .unwrap();
    });
    source.push_str("}\n");
    let dir =
        Scratch(env::temp_dir().join(format!("remelt-region-{label}-{}", std::process::id())));
    fs::create_dir(&dir.0).unwrap();
    fs::write(dir.0.join("guest.rs"), source).unwrap();
    let exe = dir.0.join(format!("guest{}", env::consts::EXE_SUFFIX));
    let mut rustc = Command::new("rustc");
    if cfg!(target_os = "linux") {
        rustc.args(["-C", "link-arg=-fuse-ld=mold"]);
    }
    assert!(
        rustc
            .current_dir(&dir.0)
            .args(["--edition=2024", "-Dwarnings", "guest.rs", "-o"])
            .arg(&exe)
            .status()
            .unwrap()
            .success()
    );
    assert!(Command::new(exe).status().unwrap().success());
}

#[test]
fn pure_adapters_preserve_interior_and_one_past_tokens() {
    for (label, branch, cost) in [("scalar", "", 3), ("dag", "br label %next\nnext:", 4)] {
        let ir = format!(
            r#"
define i64 @probe(i64 %x, ptr %p) {{
entry:
  {branch}
  %base = ptrtoint ptr %p to i64
  %sum = add i64 %base, %x
  ret i64 %sum
}}
"#
        );
        exercise::<false>(label, &ir, |check| {
            for bytes in [&[][..], &[17, 22, 81]] {
                let len = bytes.len() as u64;
                for offset in 0..=len {
                    let args = [Scalar(11), Offset(offset)];
                    check(
                        bytes,
                        &args,
                        cost + 2 * len,
                        Ok((1u64 << 32) + offset + 11),
                        bytes,
                    );
                    check(bytes, &args, cost + 2 * len - 1, Err("out of fuel"), bytes);
                }
                for offset in [len + 1, 1 << 32, u64::MAX] {
                    check(
                        bytes,
                        &[Scalar(11), Offset(offset)],
                        100,
                        Err("region offset"),
                        bytes,
                    );
                }
                check(bytes, &[Offset(0)], 100, Err("argument count"), bytes);
            }
        });
    }
}

#[test]
fn aliases_see_staged_writes_and_traps_roll_back_the_entire_region() {
    let ir = r#"
define i8 @probe(ptr %dst, i8 %x, ptr %src) {
  store i8 %x, ptr %dst
  %y = load i8, ptr %src
  ret i8 %y
}
"#;
    exercise::<false>("memory", ir, |check| {
        let input = [12, 34, 56, 78];
        for dst in 0..4 {
            let mut changed = input;
            changed[dst] = 99;
            for (src, &value) in changed.iter().enumerate() {
                let args = [Offset(dst as u64), Scalar(99), Offset(src as u64)];
                check(&input, &args, 11, Ok(value.into()), &changed);
                // The store and return succeeded, but four output bytes cost four units.
                check(&input, &args, 10, Err("out of fuel"), &input);
            }
        }
        for (dst, src, reason) in [
            (2, 4, "out of bounds"),
            (4, 0, "out of bounds"),
            (0, 5, "region offset"),
            (u64::MAX, 0, "region offset"),
        ] {
            check(
                &input,
                &[Offset(dst), Scalar(99), Offset(src)],
                100,
                Err(reason),
                &input,
            );
        }
    });
}

#[test]
fn offsets_resolve_on_both_sides_of_the_inline_argument_limit() {
    for arity in [16, 17] {
        let scalars = (0..arity - 1)
            .map(|i| format!("i64 %x{i}, "))
            .collect::<String>();
        let ir = format!(
            r#"
define i64 @probe({scalars}ptr %last) {{
  %p = ptrtoint ptr %last to i64
  %r = add i64 %x0, %p
  ret i64 %r
}}
"#
        );
        exercise::<false>("spill", &ir, |check| {
            let mut args = vec![Scalar(7); arity];
            args[arity - 1] = Offset(1);
            check(&[29], &args, 5, Ok((1u64 << 32) + 8), &[29]);
            args[arity - 1] = Offset(2);
            check(&[29], &args, 5, Err("region offset"), &[29]);
            // At the accepted maximum, offset validation still runs.
            check(&[], &vec![Offset(1); 65536], 10, Err("region offset"), &[]);
            check(&[], &vec![Offset(1); 65537], 10, Err("argument count"), &[]);
        });
    }
}

#[test]
fn checked_pointer_results_precede_copy_back_and_output_fuel() {
    for (label, body, cost) in [
        ("straight", "", 1),
        ("branch", "br label %next\nnext:", 2),
        ("view", "%v = load i8, ptr %dst", 2),
        ("write", "store i8 97, ptr %dst", 2),
    ] {
        let ir = format!(
            r#"
define ptr @probe(ptr %dst, ptr %result) {{
entry:
  {body}
  ret ptr %result
}}
"#
        );
        exercise::<true>(label, &ir, |check| {
            let input = [10, 20, 30];
            let mut expected = input;
            if label == "write" {
                expected[1] = 97;
            }
            let budget = cost + 6;
            for (result, decoded) in [
                (Null, u64::MAX),
                (Offset(0), 0),
                (Offset(1), 1),
                (Offset(3), 3),
            ] {
                let args = [Offset(1), result];
                check(&input, &args, budget, Ok(decoded), &expected);
                check(&input, &args, budget - 1, Err("out of fuel"), &input);
            }
            // A nonzero word tagged as allocation zero is not null. The high
            // end of the valid allocation and the next allocation differ too.
            for raw in [1, (1u64 << 32) + 4, 2u64 << 32, u64::MAX] {
                let args = [Offset(1), Scalar(raw)];
                check(&input, &args, budget, Err("region result"), &input);
                check(&input, &args, budget - 3, Err("region result"), &input);
                check(&input, &args, budget - 4, Err("out of fuel"), &input);
            }
            if label == "straight" || label == "branch" {
                check(&[], &[Null, Offset(0)], cost, Ok(0), &[]);
                check(&[], &[Null, Null], cost, Ok(u64::MAX), &[]);
            }
        });
    }
}

#[test]
fn variadic_only_modules_have_no_region_entry() {
    let ir =
        "target triple = \"x86_64-pc-linux-gnu\"\ndefine i32 @probe(i32 %n, ...) {\nret i32 %n\n}";
    let cases = |check: &mut Check<'_>| {
        check(&[51], &[Scalar(1)], 100, Err("unknown function"), &[51]);
    };
    exercise::<false>("private", ir, cases);
    exercise::<true>("private-pointer", ir, cases);
}

#[test]
fn immutable_regions_preserve_actual_addresses_and_scalar_words() {
    let ir = r#"
define i64 @probe(i64 %x, ptr %p) {
  %byte = load i8, ptr %p
  %wide = zext i8 %byte to i64
  %out = xor i64 %x, %wide
  ret i64 %out
}
define void @change(ptr %p) {
  store i8 9, ptr %p
  ret void
}
"#;
    let code = codegen::generate(&parser::parse(ir).unwrap()).unwrap();
    assert!(code.contains("direct_region::<POINTER>(name,bytes,args,fuel)"));
    assert!(code.contains(r#""probe"=>Some(view_region::<POINTER>"#));
    assert!(!code.contains(r#""change"=>Some(view_region"#));
    exercise::<false>("scalar-first", ir, |check| {
        let data = [53, 14, 112];
        for raw in [0, 1, 1 << 32, u64::MAX] {
            for (i, &byte) in data.iter().enumerate() {
                let args = [Scalar(raw), Offset(i as u64)];
                check(&data, &args, 10, Ok(raw ^ u64::from(byte)), &data);
                check(&data, &args, 9, Err("out of fuel"), &data);
            }
        }
        check(&data, &[], 10, Err("argument count"), &data);
        check(
            &data,
            &[Scalar(1), Null],
            7,
            Err("invalid allocation"),
            &data,
        );
        check(
            &data,
            &[Scalar(1), Offset(3)],
            7,
            Err("out of bounds"),
            &data,
        );
        check(
            &data,
            &[Scalar(1), Offset(4)],
            3,
            Err("region offset"),
            &data,
        );
        check(&data, &[Scalar(1), Offset(4)], 2, Err("out of fuel"), &data);
    });
}

#[test]
fn view_reads_both_offsets_in_the_original_region() {
    let ir = r#"
define i8 @probe(ptr %a, ptr %b) {
  %x = load i8, ptr %a
  %y = load i8, ptr %b
  %z = sub i8 %x, %y
  ret i8 %z
}
"#;
    exercise::<false>("read-pair", ir, |check| {
        let data = [3, 253, 90];
        for (i, &x) in data.iter().enumerate() {
            for (j, &y) in data.iter().enumerate() {
                let args = [Offset(i as u64), Offset(j as u64)];
                check(&data, &args, 10, Ok(x.wrapping_sub(y).into()), &data);
            }
        }
        check(
            &data,
            &[Null, Offset(2)],
            10,
            Err("invalid allocation"),
            &data,
        );
        check(
            &data,
            &[Offset(3), Offset(2)],
            10,
            Err("out of bounds"),
            &data,
        );
        check(
            &data,
            &[Scalar((1u64 << 32) + 2), Offset(0)],
            10,
            Ok(87),
            &data,
        );
    });
}
