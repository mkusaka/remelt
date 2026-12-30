#![forbid(unsafe_code)]

use remelt::{codegen, interpreter, opt, parser};

const COMPACT: &str = include_str!("cleanup.ll");

#[test]
fn shared_cleanup_preserves_normal_phi_and_charges() {
    let expanded = COMPACT
        .replace(" to label", "\n    to label")
        .replace("} cleanup", "}\n    cleanup");
    let mut normal = parser::parse(&expanded).unwrap();
    let mut compact = parser::parse(COMPACT).unwrap();
    for optimize in [false, true] {
        if optimize {
            for module in [&mut compact, &mut normal] {
                opt::promote(module);
                opt::fold(module);
            }
        }
        let expected = codegen::generate(&normal).unwrap();
        assert_eq!(codegen::generate(&compact).unwrap(), expected);
        for x in [0u64, 1, 1 << 63, u64::MAX] {
            for (flag, value) in [(0, x.wrapping_sub(1)), (1, x.wrapping_add(1))] {
                let args = [flag, x];
                let run = |fuel| interpreter::run(&compact, "choose", &args, fuel);
                assert_eq!(run(7), Ok(value));
                assert_eq!(run(6), Err("out of fuel".into()));
            }
        }
    }
}

#[test]
fn guest_traps_do_not_select_the_unwind_edge() {
    let ir = COMPACT.replace("add i64 %x, %delta", "udiv i64 %delta, %x");
    let module = parser::parse(&ir).unwrap();
    for flag in [0, 1] {
        let result = interpreter::run(&module, "choose", &[flag, 0], 7);
        assert_eq!(result, Err("division by zero".into()));
    }
}

#[test]
fn cleanup_does_not_hide_invalid_normal_edges() {
    for (from, to) in [
        ("to label %join", "to label %cleanup"),
        ("unwind label %cleanup", "unwind label %join"),
        ("@step(i64 %x, i64 1)", "@external(i64 %x, i64 1)"),
        ("[ %a, %left ]", "[ %a, %right ]"),
        ("[ %a, %left ]", "[ %b, %left ]"),
        ("} cleanup", "} catch ptr null"),
    ] {
        let ir = COMPACT.replace(from, to);
        assert_ne!(ir, COMPACT);
        assert!(parser::parse(&ir).is_err(), "{to}");
    }
}
