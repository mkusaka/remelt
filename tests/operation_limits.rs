#![forbid(unsafe_code)]

use remelt::{
    interpreter::{
        self, Instance,
        RegionArg::{Offset, Scalar},
    },
    parser,
};

#[test]
fn atomic_alignment_requires_a_power_of_two_in_the_width_range() {
    for align in [4u64, 8, 12, 1 << 32, 1 << 33] {
        for (write, read) in [(align, 8), (8, align)] {
            let ir = format!(
                "define i64 @f(ptr %p) {{
                store atomic i64 42, ptr %p release, align {write}
                %v = load atomic i64, ptr %p acquire, align {read}
                ret i64 %v
            }}"
            );
            if align == 8 || align == 1 << 32 {
                let m = parser::parse(&ir).unwrap();
                let mut bytes = [0; 8];
                assert_eq!(
                    interpreter::run_with_buffer(&m, "f", &mut bytes, &[], 100),
                    Ok(42)
                );
                assert_eq!(bytes, 42u64.to_le_bytes());
            } else {
                let error = parser::parse(&ir).err().unwrap();
                assert!(error.contains("invalid atomic alignment"), "{error}");
            }
        }
    }
}

#[test]
fn callbr_rejects_identical_fallthrough_and_jump_destinations() {
    let ir = r#"target triple = "x86_64-pc-linux-gnu"
define i8 @f() {
    callbr void asm sideeffect "jmp ${0:l}", "!i"() to label %done [label %done]
done:
    ret i8 1
}"#;
    let error = parser::parse(ir).err().unwrap();
    assert!(error.contains("duplicate callbr successor"), "{error}");
}

#[test]
fn indirect_calls_require_an_exact_token_and_close_the_session_on_a_trap() {
    let m = parser::parse(
        r#"target triple = "x86_64-pc-linux-gnu"
define i32 @variadic(i32 %x, ...) {
    ret i32 %x
}
define i32 @inc(i32 %x) {
    %r = add i32 %x, 1
    ret i32 %r
}
define ptr @address() {
    ret ptr @inc
}
define i32 @apply(ptr %f, i32 %x) {
    %r = call i32 %f(i32 %x)
    ret i32 %r
}"#,
    )
    .unwrap();
    let token = interpreter::run(&m, "address", &[], 100).unwrap();
    for bad in [0, token + 1] {
        let mut session = Instance::new(&m);
        assert_eq!(session.run("apply", &[token, 41], 100), Ok(42));
        assert_eq!(
            session.run("apply", &[bad, 41], 100),
            Err("invalid indirect target".into())
        );
        assert_eq!(
            session.run("apply", &[token, 41], 100),
            Err("instance closed".into())
        );
    }
    assert_eq!(
        Instance::new(&m).run("variadic", &[1], 100),
        Err("unknown function".into())
    );
}

#[test]
fn a_spilled_buffer_keeps_the_last_scalar_and_pointer_in_order() {
    for n in [15, 16] {
        let fields = (0..n)
            .map(|i| format!("i8 %v{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        let m = parser::parse(&format!(
            "define i8 @f({fields}, ptr %p) {{
            store i8 %v{}, ptr %p
            ret i8 %v0
        }}",
            n - 1
        ))
        .unwrap();
        let words: Vec<_> = (1..=n).collect();
        let mut bytes = [0];
        assert_eq!(
            interpreter::run_with_buffer_at(&m, "f", &mut bytes, &words, 100, words.len()),
            Ok(1)
        );
        assert_eq!(bytes, [n as u8]);
        let mut region: Vec<_> = words.iter().copied().map(Scalar).collect();
        region.push(Offset(0));
        bytes[0] = 0;
        assert_eq!(
            interpreter::run_with_region(&m, "f", &mut bytes, &region, 100),
            Ok(1)
        );
        assert_eq!(bytes, [n as u8]);
    }
}

#[test]
fn maximum_argument_count_includes_the_buffer_word() {
    let m = parser::parse("define i8 @f(ptr %p) {\nret i8 42\n}").unwrap();
    let mut bytes = [7];
    for (n, error) in [(65535, "out of fuel"), (65536, "argument count")] {
        assert_eq!(
            interpreter::run_with_buffer(&m, "f", &mut bytes, &vec![0; n], 0),
            Err(error.into())
        );
    }
    // An invalid first offset distinguishes resolving an accepted-length slice
    // from rejecting the count before examining any arguments.
    for (n, error) in [(65536, "region offset"), (65537, "argument count")] {
        assert_eq!(
            interpreter::run_with_region(&m, "f", &mut bytes, &vec![Offset(2); n], 100),
            Err(error.into())
        );
    }
    assert_eq!(bytes, [7]);
}

#[test]
fn immediate_funnel_counts_wrap_at_the_lane_width() {
    for (op, values) in [("fshl", [0xab, 0xbc]), ("fshr", [0xcd, 0xbc])] {
        for (count, expected) in [8, 12].into_iter().zip(values) {
            let ir = format!(
                "declare i8 @llvm.{op}.i8(i8, i8, i8)
                define i8 @f(i8 %x, i8 %y) {{
                    %v = call i8 @llvm.{op}.i8(i8 %x, i8 %y, i8 {count}) #0
                    ret i8 %v
                }}
                attributes #0 = {{ nounwind }}"
            );
            let m = parser::parse(&ir).unwrap();
            assert_eq!(interpreter::run(&m, "f", &[0xab, 0xcd], 100), Ok(expected));
        }
    }
}
