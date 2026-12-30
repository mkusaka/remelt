#![forbid(unsafe_code)]

use remelt::interpreter::{Instance, run};
use remelt::parser::{parse, parse_with_guest_globals};

const STATE: &str = r#"
@links = private constant [2 x ptr] [ptr @right, ptr @left]
@left = dso_local global i32 7
@hidden = internal global i32 17
@right = global i32 31

define i32 @tick() {
  %p = load ptr, ptr @links
  %old = load i32, ptr %p
  %x = load i32, ptr @left
  %next = add i32 %old, %x
  store i32 %next, ptr %p
  ret i32 %next
}

define i32 @neighbor() {
  %x = load i32, ptr @hidden
  ret i32 %x
}
"#;

#[test]
fn manifest_order_does_not_change_forward_references_or_instance_state() {
    for names in [["left", "right"], ["right", "left"]] {
        let module = parse_with_guest_globals(STATE, &names).unwrap();
        assert_eq!(module.writable.len(), 3);
        for (data, initial) in module.writable.iter().zip([7u32, 17, 31]) {
            assert_eq!(data, &initial.to_le_bytes());
        }
        // The private writable definition also consumes an index. The
        // forward initializer names the last and first slots, in that order.
        let expected = [0xc000_0002_0000_0000u64, 0xc000_0000_0000_0000];
        assert_eq!(module.globals[0], expected.map(u64::to_le_bytes).concat());
        let mut first = Instance::new(&module);
        let mut second = Instance::new(&module);
        assert_eq!(first.run("tick", &[], 128), Ok(38));
        assert_eq!(first.run("tick", &[], 128), Ok(45));
        assert_eq!(second.run("tick", &[], 128), Ok(38));
        assert_eq!(first.run("neighbor", &[], 128), Ok(17));
        assert!(first.run("tick", &[], 0).is_err());
        assert_eq!(first.run("tick", &[], 128), Err("instance closed".into()));
        assert_eq!(second.run("tick", &[], 128), Ok(45));
        assert_eq!(run(&module, "tick", &[], 128), Ok(38));
    }
}

#[test]
fn only_defined_external_writable_names_are_eligible() {
    assert!(parse(STATE).is_err());
    for invalid in ["", "left", "right", "links", "hidden", "missing", "tick"] {
        assert!(parse_with_guest_globals(STATE, &["left", "right", invalid]).is_err());
    }
    for invalid in [
        "private global i32 7",
        "internal global i32 7",
        "dso_local constant i32 7",
        "external global i32",
    ] {
        let ir = STATE.replace("dso_local global i32 7", invalid);
        assert!(parse_with_guest_globals(&ir, &["left", "right"]).is_err());
    }
    let duplicate = format!("{STATE}\n@left = internal global i32 99\n");
    let error = parse_with_guest_globals(&duplicate, &["left", "right"]).unwrap_err();
    assert!(error.contains("duplicate global"), "{error}");
}

#[test]
fn manifest_limit_and_last_slot() {
    let mut ir = String::new();
    let names: Vec<_> = (0..1024).map(|i| format!("g{i}")).collect();
    for (i, name) in names.iter().enumerate() {
        ir.push_str(&format!("@{name} = global i32 {i}\n"));
    }
    ir.push_str("define i32 @read() {\n%v = load i32, ptr @g1023\nret i32 %v\n}\n");
    let mut requested: Vec<_> = names.iter().rev().map(String::as_str).collect();
    let module = parse_with_guest_globals(&ir, &requested).unwrap();
    assert_eq!(run(&module, "read", &[], 8192), Ok(1023));
    requested.push("extra");
    assert_eq!(
        parse_with_guest_globals(&ir, &requested).unwrap_err(),
        "too many guest globals"
    );
}
