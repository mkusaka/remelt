#![forbid(unsafe_code)]
use remelt::{Inst, Val, codegen, interpreter, parser};

#[test]
fn forward_wrapper_uses_padded_table_layout() {
    let m = parser::parse(
        r#"
%Wrapper = type { %Table }
%Table = type { [4096 x i32], ptr, ptr, i32, i32, i32 }
define i32 @probe(i64 %index) {
  %p = alloca %Wrapper, align 8
  %elem = getelementptr %Wrapper, ptr %p, i64 0, i32 0, i32 0, i64 %index
  %field = getelementptr %Wrapper, ptr %p, i64 0, i32 0, i32 5
  store i32 5, ptr %elem
  store i32 19, ptr %field
  %v = load i32, ptr %elem
  %r = add i32 %v, 7
  ret i32 %r
}
"#,
    )
    .unwrap();
    let b = &m.functions[0].blocks[0];
    assert!(matches!(b[0], Inst::Alloca(_, 16416)));
    assert!(matches!(b[1], Inst::Gep(_, _, 4, 64, Val::Reg(0))));
    assert!(matches!(b[2], Inst::Gep(_, _, 1, 64, Val::Imm(16408))));
    assert_eq!(interpreter::run(&m, "probe", &[4095], 100), Ok(12));
    assert!(codegen::generate(&m).is_ok());
}

#[test]
fn dynamic_index_combines_with_outer_and_inner_padding() {
    let m = parser::parse(
        r#"
%Inner = type { i8, [3 x i32], i16 }
%Outer = type { i8, %Inner, i8 }
define i32 @probe(i64 %i) {
  %p = alloca %Outer
  %cell = getelementptr %Outer, ptr %p, i64 0, i32 1, i32 1, i64 %i
  store i32 123, ptr %cell
  %known = getelementptr i8, ptr %p, i64 16
  %v = load i32, ptr %known
  ret i32 %v
}
"#,
    )
    .unwrap();
    let b = &m.functions[0].blocks[0];
    assert!(matches!(b[0], Inst::Alloca(_, 28)));
    assert!(matches!(b[1], Inst::Gep(_, _, 1, 64, Val::Imm(8))));
    assert_eq!(interpreter::run(&m, "probe", &[2], 100), Ok(123));
    assert!(interpreter::run(&m, "probe", &[10], 100).is_err());
}

#[test]
fn nested_type_budgets_and_cycles_are_checked() {
    let body = "define void @f() {\nret void\n}";
    for definition in [
        "%A = type { %B }\n%B = type { %A }",
        "%A = type { %Missing }",
        "%A = type { [1 x [1 x i8]] }",
        "%A = type { [0 x i32] }",
        "%A = type { [16777216 x i8], i8 }",
        "%A = type { [8388609 x i8] }\n%B = type { %A, %A }",
    ] {
        assert!(
            parser::parse(&format!("{definition}\n{body}")).is_err(),
            "{definition}"
        );
    }
    let mut chain = String::from("%T0 = type { i8 }\n");
    for i in 1..16 {
        chain.push_str(&format!("%T{i} = type {{ %T{} }}\n", i - 1));
    }
    assert!(parser::parse(&format!("{chain}{body}")).is_ok());
    assert!(parser::parse(&format!("{chain}%T16 = type {{ %T15 }}\n{body}")).is_err());
}

#[test]
fn constant_single_integer_record_uses_declared_field_bits() {
    for (width, value, expected) in [
        (8, -1, 255u64),
        (16, 513, 513),
        (32, 1, 1),
        (64, -2, u64::MAX - 1),
    ] {
        let ir = format!(
            "@g = private unnamed_addr constant %Word {{ i{width} {value} }}, align 8
%Word = type {{ i{width} }}
define i{width} @read() {{
    %r = load i{width}, ptr @g
    ret i{width} %r
}}"
        );
        let module = parser::parse(&ir).unwrap();
        assert_eq!(module.globals[0], expected.to_le_bytes()[..width / 8]);
        assert_eq!(interpreter::run(&module, "read", &[], 100), Ok(expected));
        assert!(codegen::generate(&module).is_ok());
    }
}

#[test]
fn global_record_rejects_layout_and_initializer_mismatches() {
    for (fields, initializer) in [
        ("float", "{ i32 1 }"),
        ("i32", "{ float 1.0 }"),
        ("i32", "{ i16 1 }"),
        ("i8", "{ i8 256 }"),
        ("i32", "{ i32 1, i32 2 }"),
        ("i16, i16", "{ i32 1 }"),
        ("[4 x i8]", "{ i32 1 }"),
        ("%Outer", "{ i32 1 }"),
        ("ptr", "{ i64 1 }"),
        ("i32", "zeroinitializer extra"),
        ("i32", "{ i32 undef }"),
        ("i32", "{ i32 1 } extra"),
    ] {
        let ir = format!(
            "%Outer = type {{ i32 }}\n%Word = type {{ {fields} }}\n@g = internal constant %Word {initializer}\ndefine void @f() {{\nret void\n}}"
        );
        assert!(
            parser::parse(&ir)
                .unwrap_err()
                .starts_with("line 3: global:"),
            "{fields} {initializer}"
        );
    }
    let full = "%Word = type { i32 }\n@a = private constant [1048576 x i8] zeroinitializer\n@b = internal constant %Word {i32 1}\ndefine void @f() {\nret void\n}";
    assert!(
        parser::parse(full)
            .unwrap_err()
            .contains("global byte budget exceeded")
    );
}

#[test]
fn dynamic_array_of_records_uses_padded_stride_and_field_alignment() {
    let m = parser::parse(
        r#"
%Outer = type { i8, [3 x %Item], i32 }
%Item = type { i32, [3 x i16] }
define i16 @probe(i64 %i, i32 %j) {
  %p = alloca %Outer
  %cell = getelementptr %Outer, ptr %p, i64 0, i32 1, i64 %i, i32 1, i32 %j
  store i16 321, ptr %cell
  %known = getelementptr i8, ptr %p, i64 36
  %result = load i16, ptr %known
  ret i16 %result
}
define i16 @array(i64 %i, i32 %j) {
  %p = alloca [3 x %Item]
  %cell = getelementptr [3 x %Item], ptr %p, i64 0, i64 %i, i32 1, i32 %j
  store i16 123, ptr %cell
  %known = getelementptr i8, ptr %p, i64 32
  %result = load i16, ptr %known
  ret i16 %result
}
"#,
    )
    .unwrap();
    assert!(matches!(m.functions[0].blocks[0][0], Inst::Alloca(_, 44)));
    assert!(matches!(m.functions[1].blocks[0][0], Inst::Alloca(_, 36)));
    assert_eq!(interpreter::run(&m, "probe", &[2, 2], 100), Ok(321));
    assert_eq!(interpreter::run(&m, "array", &[2, 2], 100), Ok(123));
    assert!(interpreter::run(&m, "array", &[3, 0], 100).is_err());
    for ty in ["[0 x %A]", "[1 x %Missing]", "[1 x %B]", "[16777216 x %A]"] {
        let ir =
            format!("%A = type {{ i32 }}\n%B = type {{ {ty} }}\ndefine void @f() {{\nret void\n}}");
        assert!(parser::parse(&ir).is_err(), "{ty}");
    }
}

#[test]
fn record_zero_initializer_includes_internal_and_tail_padding() {
    for (fields, size) in [("i32", 4), ("i8, i32, i16", 12), ("ptr, i32", 16)] {
        let text = format!(
            "%Word = type {{ {fields} }}\n@g = internal constant %Word zeroinitializer\ndefine void @f() {{\nret void\n}}"
        );
        let module = parser::parse(&text).unwrap();
        assert_eq!(module.globals[0], vec![0; size]);
    }
}
