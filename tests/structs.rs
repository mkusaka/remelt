#![forbid(unsafe_code)]

use remelt::{Inst, Val, codegen, interpreter, opt, parser};

const LAYOUT: &str = "target datalayout = \"e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128\"";
const FIELDS: &str = "{ i8, i32, i16, double, ptr, i1, i64, float, i8 }";

#[test]
fn scalar_offsets_and_tail_padding() {
    // Distinct widths expose both internal gaps and tail padding. Check the
    // offset of each field independently of the memory implementation.
    let mut ir = format!("{LAYOUT}\ndefine void @layout() {{\n%p = alloca {FIELDS}, align 8\n");
    let offsets = [0, 4, 8, 16, 24, 32, 40, 48, 52];
    for i in 0..offsets.len() {
        ir.push_str(&format!(
            "%f{i} = getelementptr inbounds {FIELDS}, ptr %p, i64 0, i32 {i}\n"
        ));
    }
    ir.push_str(&format!(
        "%end = getelementptr {FIELDS}, ptr %p, i32 1\nret void\n}}"
    ));
    let module = parser::parse(&ir).unwrap();
    let block = &module.functions[0].blocks[0];
    assert!(matches!(block[0], Inst::Alloca(0, 56)));
    for (idx, expected) in offsets.iter().enumerate() {
        assert!(matches!(block[idx+1], Inst::Gep(_,Val::Reg(0),1,64,Val::Imm(n)) if n==*expected));
    }
    assert!(matches!(
        block[10],
        Inst::Gep(_, Val::Reg(0), 56, 32, Val::Imm(1))
    ));
}

#[test]
fn field_address_matches_an_independent_byte_offset() {
    let ir = format!(
        "{LAYOUT}
define i32 @read() {{
    %p = alloca {{ i8, i32, i8 }}
    %field = getelementptr {{ i8, i32, i8 }}, ptr %p, i32 0, i32 1
    store i32 12345, ptr %field
    %byte = getelementptr i8, ptr %p, i64 4
    %v = load i32, ptr %byte
    ret i32 %v
}}"
    );
    let mut m = parser::parse(&ir).unwrap();
    assert_eq!(interpreter::run(&m, "read", &[], 20), Ok(12345));
    opt::promote(&mut m);
    opt::fold(&mut m);
    assert_eq!(interpreter::run(&m, "read", &[], 20), Ok(12345));
    assert!(codegen::generate(&m).is_ok());
}

#[test]
fn reject_nonconstant_fields_and_nonstandard_layouts() {
    for indices in [
        "i32 0, i32 %n",
        "i32 1, i32 2",
        "i32 0, i64 1",
        "i32 0, i32 2",
        "i32 0, i32 -1",
        "i32 0, i32 1, i32 0",
    ] {
        let ir = format!(
            "define ptr @f(ptr %p, i32 %n) {{\n%a = getelementptr {{ i8, i32 }}, ptr %p, {indices}\nret ptr %a\n}}"
        );
        assert!(parser::parse(&ir).is_err(), "{indices}");
    }
    for fields in [
        "{}",
        "<{i8,i64}>",
        "{i8, {i32}}",
        "{i8, [2 x i24]}",
        "{i24, i32}",
        "%named",
    ] {
        let ir = format!("define void @f() {{\n%a = alloca {fields}\nret void\n}}");
        assert!(parser::parse(&ir).is_err(), "{fields}");
    }
    for layout in [
        "e-i64:32",
        "e-i32:64-i64:64",
        "e-p:64:32-i64:64",
        "e-p:64:64:64:32-i64:64",
        "e-a:128-i64:64",
        "e-A1-i64:64",
        "e-i32:32",
    ] {
        let ir = format!(
            "target datalayout = \"{layout}\"\ndefine void @f() {{\n%a = alloca {FIELDS}\nret void\n}}"
        );
        assert!(parser::parse(&ir).is_err(), "{layout}");
    }
}

#[test]
fn named_types_have_separate_local_and_module_namespaces() {
    let text = "
%pair = type { i8, i32 }
define i8 @probe() {
  %pair = alloca %pair
  %p = getelementptr %pair, ptr %pair, i64 0, i32 1
  store i32 71, ptr %p
  %q = getelementptr %alias, ptr %pair, i64 0, i32 2
  %v = load i8, ptr %q
  ret i8 %v
}
%alias = type { i16, i16, i8 }";
    let m = parser::parse(text).unwrap();
    assert_eq!(interpreter::run(&m, "probe", &[], 100), Ok(71));
    let literal = text
        .replace("%pair = type { i8, i32 }", "")
        .replace("%alias = type { i16, i16, i8 }", "")
        .replace("alloca %pair", "alloca { i8, i32 }")
        .replace("getelementptr %pair", "getelementptr { i8, i32 }")
        .replace("getelementptr %alias", "getelementptr { i16, i16, i8 }");
    assert_eq!(
        codegen::generate(&m),
        codegen::generate(&parser::parse(&literal).unwrap())
    );
}

#[test]
fn named_type_errors_report_definition_or_use_line() {
    for (definition, expected) in [
        ("%A = type opaque", "line 1: named struct"),
        ("%A = type <{i32}>", "line 1: named struct"),
        ("%A = type { %A }", "line 1: named struct"),
        (
            "%A = type {i8}\n%A = type {i8}",
            "line 2: duplicate named struct",
        ),
        ("%B = type {i8}", "line 3: unknown named struct"),
        ("%A = type {i32} extra", "line 1: named struct"),
    ] {
        let ir = format!("{definition}\ndefine void @f() {{\n%p = alloca %A\nret void\n}}");
        let err = parser::parse(&ir).unwrap_err();
        assert!(err.starts_with(expected), "{err}");
    }
}

#[test]
fn dynamic_record_stride_precedes_nested_projection() {
    let ir = r#"
%Inner = type { i8, [3 x i16] }
%Outer = type { i64, %Inner, i8 }
define i16 @pick(ptr %p, i16 %step, i64 %lane) {
  %next = getelementptr %Outer, ptr %p, i32 1
  %q = getelementptr %Outer, ptr %next, i16 %step, i32 1, i32 1, i64 %lane
  %v = load i16, ptr %q
  ret i16 %v
}
define i8 @literal(ptr %p) {
  %q = getelementptr { i32, i8 }, ptr %p, i64 1, i32 1
  %v = load i8, ptr %q
  ret i8 %v
}
"#;
    let m = parser::parse(ir).unwrap();
    let mut data = std::array::from_fn::<u8, 72, _>(|i| i as u8);
    for (step, base) in [(65535, 0usize), (0, 24), (1, 48)] {
        for lane in 0..3 {
            let offset = base + 10 + 2 * lane;
            let value = u16::from_le_bytes([data[offset], data[offset + 1]]);
            assert_eq!(
                interpreter::run_with_buffer(&m, "pick", &mut data, &[step, lane as u64], 200),
                Ok(value.into())
            );
        }
    }
    assert!(interpreter::run_with_buffer(&m, "pick", &mut data, &[2, 0], 200).is_err());
    assert_eq!(
        interpreter::run_with_buffer(&m, "literal", &mut data, &[], 200),
        Ok(12)
    );
    codegen::generate(&m).unwrap();
}

#[test]
fn phi_undef_refinement_preserves_other_incoming_values() {
    let mut m = parser::parse(
        r#"
define i32 @pick(i1 %cond) {
entry:
  br i1 %cond, label %alt, label %merge
alt:
  br label %merge
merge:
  %v = phi i32 [undef, %entry], [39, %alt]
  %r = add i32 %v, 3
  ret i32 %r
}
"#,
    )
    .unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::fold(&mut m);
        }
        assert_eq!(interpreter::run(&m, "pick", &[0], 10), Ok(3));
        assert_eq!(interpreter::run(&m, "pick", &[1], 10), Ok(42));
    }
}

#[test]
fn literal_array_member_uses_the_element_alignment() {
    let module = parser::parse(
        "define i16 @f() {
  %p = alloca {i8, [2 x i16]}
  %tail = getelementptr {i8, [2 x i16]}, ptr %p, i32 0, i32 1, i64 1
  store i16 321, ptr %tail
  %raw = getelementptr i8, ptr %p, i64 4
  %value = load i16, ptr %raw
  ret i16 %value
}",
    )
    .unwrap();
    assert_eq!(remelt::interpreter::run(&module, "f", &[], 256), Ok(321));
}

#[test]
fn packed_byte_tables_preserve_run_boundaries() {
    let ty = "<{ [2 x i8], [3 x i8], [1 x i8] }>";
    let data = r#"<{ [2 x i8] c"Az", [3 x i8] zeroinitializer, [1 x i8] c"!" }>"#;
    let module = |ty: &str, data: &str| {
        parser::parse(&format!(
            "{LAYOUT}\n@bytes = internal constant {ty} {data}, align 1
        define i8 @get(i64 %i) {{
        %p = getelementptr inbounds [6 x i8], ptr @bytes, i64 0, i64 %i
        %v = load i8, ptr %p
        ret i8 %v
        }}"
        ))
    };
    for (init, expected) in [(data, b"Az\0\0\0!"), ("zeroinitializer", &[0; 6])] {
        let m = module(ty, init).unwrap();
        for (i, &v) in expected.iter().enumerate() {
            assert_eq!(interpreter::run(&m, "get", &[i as u64], 32), Ok(v.into()));
        }
        assert!(interpreter::run(&m, "get", &[6], 32).is_err());
    }
    for bad in ["<{ i8, i32 }>", "<{ [3 x i16] }>", "<{ [6 x i8] }"] {
        assert!(module(bad, "zeroinitializer").is_err());
    }
    assert!(module(ty, data.trim_end_matches('>')).is_err());
    assert!(module(ty, &data.replace("3 x", "4 x")).is_err());
}

#[test]
fn packed_outer_record_retains_inner_padding_and_uses_byte_alignment() {
    let text = r#"
%Inner = type { i8, i32 }
%Packed = type <{ i8, %Inner, i16 }>
%Outer = type { i8, [2 x %Packed], i32 }
define i32 @read(ptr %p, i64 %row, i64 %column) {
  %q = getelementptr %Outer, ptr %p, i64 %row, i32 1, i64 %column, i32 1, i32 1
  %v = load i32, ptr %q, align 1
  ret i32 %v
}
"#;
    let ir = format!("{LAYOUT}\n{text}");
    let mut m = parser::parse(&ir).unwrap();
    let mut data = std::array::from_fn::<u8, 56, _>(|i| i as u8);
    for _ in 0..2 {
        for row in 0..2 {
            for column in 0..2 {
                // Outer stride 28, array offset 1, packed stride 11,
                // nested record offset 1, natural i32 offset 4.
                let offset = row * 28 + 1 + column * 11 + 1 + 4;
                let bits = u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap());
                let args = [row as u64, column as u64];
                assert_eq!(
                    interpreter::run_with_buffer(&m, "read", &mut data, &args, 200),
                    Ok(u64::from(bits))
                );
            }
        }
        assert!(interpreter::run_with_buffer(&m, "read", &mut data, &[2, 0], 200).is_err());
        opt::promote(&mut m);
        opt::fold(&mut m);
    }
    assert!(parser::parse(text).is_err());
    for bad in [
        ir.replace("i16 }>", "i16 }"),
        ir.replace("i16 }>", "i16 }>>"),
        ir.replace("i16 }>", "i16 >"),
        ir.replace("i16 }>", "%Packed }>"),
        ir.replace("i16 }>", "i16 }> extra"),
    ] {
        assert_ne!(bad, ir);
        assert!(parser::parse(&bad).is_err());
    }
}
