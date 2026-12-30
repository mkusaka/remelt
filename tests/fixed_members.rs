#![forbid(unsafe_code)]

use remelt::interpreter::{Instance, run};
use remelt::parser::{parse, parse_with_guest_globals};

const PADDED: &str = r#"
%Row = type { i8, [2 x i32], i8 }
@rows = private constant [2 x %Row] [%Row { i8 9, [2 x i32] [i32 255, i32 -2], i8 10 }, %Row { i8 11, [2 x i32] zeroinitializer, i8 12 }]
define i32 @field(i64 %r, i64 %i) {
  %p = getelementptr %Row, ptr @rows, i64 %r, i32 1, i64 %i
  %x = load i32, ptr %p
  ret i32 %x
}
"#;

#[test]
fn constants_preserve_prefix_gaps_elements_and_tail_padding() {
    let module = parse(PADDED).unwrap();
    let first = [9, 0, 0, 0, 255, 0, 0, 0, 254, 255, 255, 255, 10, 0, 0, 0];
    let second = [11, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 12, 0, 0, 0];
    assert_eq!(module.globals[0], [first, second].concat());
    for (r, i, value) in [(0, 0, 255), (0, 1, 0xffff_fffe), (1, 0, 0), (1, 1, 0)] {
        assert_eq!(run(&module, "field", &[r, i], 128), Ok(value));
    }
    assert!(run(&module, "field", &[2, 0], 128).is_err());
}

#[test]
fn pointer_members_resolve_forward_names_in_declared_order() {
    let ir = r#"
%Refs = type { i8, [2 x ptr], i8 }
@refs = private constant %Refs { i8 1, [2 x ptr] [ptr @last, ptr @next], i8 2 }
@next = private constant i32 41
@last = private constant i32 43
define i32 @follow(i64 %i) {
  %p = getelementptr %Refs, ptr @refs, i64 0, i32 1, i64 %i
  %q = load ptr, ptr %p
  %v = load i32, ptr %q
  ret i32 %v
}
"#;
    let module = parse(ir).unwrap();
    let mut image = [0; 32];
    image[0] = 1;
    image[8..16].copy_from_slice(&0x8000_0002_0000_0000u64.to_le_bytes());
    image[16..24].copy_from_slice(&0x8000_0001_0000_0000u64.to_le_bytes());
    image[24] = 2;
    assert_eq!(module.globals[0], image);
    assert_eq!(run(&module, "follow", &[0], 128), Ok(43));
    assert_eq!(run(&module, "follow", &[1], 128), Ok(41));
    assert!(parse(&ir.replace("ptr @last", "ptr @missing")).is_err());
}

#[test]
fn writable_members_are_initialized_per_guest() {
    let ir = r#"
%Row = type { i8, [2 x i32], i8 }
@state = global %Row { i8 1, [2 x i32] [i32 7, i32 9], i8 3 }
define i32 @exchange(i64 %i, i32 %v) {
  %p = getelementptr %Row, ptr @state, i64 0, i32 1, i64 %i
  %old = load i32, ptr %p
  store i32 %v, ptr %p
  ret i32 %old
}
"#;
    assert!(parse(ir).is_err());
    let module = parse_with_guest_globals(ir, &["state"]).unwrap();
    let mut a = Instance::new(&module);
    let mut b = Instance::new(&module);
    assert_eq!(a.run("exchange", &[1, 100], 128), Ok(9));
    assert_eq!(a.run("exchange", &[0, 101], 128), Ok(7));
    assert_eq!(a.run("exchange", &[1, 102], 128), Ok(100));
    assert_eq!(b.run("exchange", &[1, 103], 128), Ok(9));
    assert_eq!(b.run("exchange", &[0, 104], 128), Ok(7));
}

#[test]
fn reject_inconsistent_dimensions_even_with_the_same_byte_extent() {
    for (before, after) in [
        ("[2 x i32] zeroinitializer", "[1 x i64] zeroinitializer"),
        ("[2 x i32] zeroinitializer", "[2 x i16] zeroinitializer"),
        ("[2 x i32] zeroinitializer", "[3 x i32] zeroinitializer"),
        ("[i32 255, i32 -2]", "[i32 255]"),
        ("[i32 255, i32 -2]", "[i32 255, i32 -2, i32 42]"),
        ("[i32 255, i32 -2]", "[i32 255, i16 -2]"),
    ] {
        let changed = PADDED.replace(before, after);
        assert_ne!(changed, PADDED);
        assert!(parse(&changed).unwrap_err().contains("global:"), "{after}");
    }
}

#[test]
fn tail_padding_counts_against_the_global_budget() {
    let parse_size = |n| {
        parse(&format!(
            "%Row = type {{ i8, [{n} x i32], i8 }}\n@row = private constant %Row zeroinitializer\ndefine i32 @answer() {{\nret i32 42\n}}\n"
        ))
    };
    // 4 + 262142 * 4 + 1 + 3 = exactly one MiB.
    assert_eq!(parse_size(262142).unwrap().globals[0].len(), 1 << 20);
    assert!(
        parse_size(262143)
            .unwrap_err()
            .contains("global byte budget")
    );
    // With one byte already installed, the last payload byte fits,
    // but the final three alignment bytes take the object over budget.
    let prefixed = "@prefix = private constant i8 0\n%Row = type { i8, [262142 x i32], i8 }\n@row = private constant %Row zeroinitializer\ndefine i32 @answer() {\nret i32 42\n}\n";
    assert!(parse(prefixed).unwrap_err().contains("global byte budget"));
    assert!(parse_size(0).is_err());
    assert!(parse_size(usize::MAX).is_err());
}
