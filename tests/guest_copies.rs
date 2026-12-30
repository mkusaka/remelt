#![forbid(unsafe_code)]
use remelt::{interpreter, opt, parser};

#[test]
fn fastcc_record_is_copied_before_mutation() {
    let ir = r#"
target triple = "x86_64-pc-linux-gnu"
%Mark = type { i64, i64, i64 }
define internal fastcc i64 @observe(ptr byval(%Mark) align 8 %copy) {
    %p = getelementptr %Mark, ptr %copy, i64 0, i32 2
    %old = load i64, ptr %p
    store i64 7, ptr %p
    ret i64 %old
}
define i64 @check(ptr %original) {
    %a = call fastcc i64 @observe(ptr byval(%Mark) align 8 %original)
    ret i64 %a
}
"#;
    for invalid in [
        ir.replace("call fastcc", "call"),
        ir.replace("internal fastcc", "internal"),
        ir.replace("byval(%Mark) align 8 %original", "%original"),
        ir.replace("x86_64-pc-linux-gnu", "x86_64-pc-windows-msvc"),
    ] {
        assert!(parser::parse(&invalid).is_err(), "{invalid}");
    }
    let mut module = parser::parse(ir).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut module);
            opt::narrow_unsigned(&mut module);
            opt::fold(&mut module);
        }
        let mut bytes = [0_u8; 24];
        bytes[16..].copy_from_slice(&42_u64.to_le_bytes());
        let before = bytes;
        assert_eq!(
            interpreter::run_with_buffer(&module, "check", &mut bytes, &[], 500),
            Ok(42)
        );
        assert_eq!(bytes, before);
        assert!(
            interpreter::run_with_buffer(&module, "check", &mut bytes[..23], &[], 500).is_err()
        );
    }
}

#[test]
fn pointer_lanes_survive_overlapping_transfer_and_cannot_alias_numbers() {
    let ir = r#"
define i8 @shift(ptr %p) {
    %slots = alloca [3 x ptr]
    %second = getelementptr ptr, ptr %slots, i64 1
    %third = getelementptr ptr, ptr %slots, i64 2
    store ptr null, ptr %slots
    store ptr %p, ptr %second
    %pair = load <2 x ptr>, ptr %slots, align 8
    store <2 x ptr> %pair, ptr %second, align 8
    %left = load ptr, ptr %second
    %right = load ptr, ptr %third
    %ok = icmp eq ptr %left, null
    %byte = load i8, ptr %right
    %result = select i1 %ok, i8 %byte, i8 0
    ret i8 %result
}
"#;
    let module = parser::parse(ir).unwrap();
    assert_eq!(
        interpreter::run_with_buffer(&module, "shift", &mut [213], &[], 500),
        Ok(213)
    );
    for invalid in [
        ir.replace("store <2 x ptr>", "store <2 x i64>"),
        ir.replace("load <2 x ptr>", "load <2 x i64>"),
        ir.replace("store <2 x ptr>", "store <4 x ptr>"),
        ir.replace("<2 x ptr> %pair", "<2 x ptr> <ptr 3, ptr 4>"),
        ir.replace("<2 x ptr>", "<2 x ptr addrspace(1)>"),
    ] {
        assert!(parser::parse(&invalid).is_err(), "{invalid}");
    }
}

#[test]
fn strdup_allocates_through_the_terminator() {
    let ir = r#"
declare ptr @strdup(ptr)
declare void @free(ptr)
define i8 @check(ptr %src, i64 %at) {
    %dup = call ptr @strdup(ptr %src)
    %null = icmp eq ptr %dup, null
    br i1 %null, label %failed, label %success
failed:
    ret i8 17
success:
    %p = getelementptr i8, ptr %dup, i64 %at
    %v = load i8, ptr %p
    store i8 33, ptr %p
    call void @free(ptr %dup)
    ret i8 %v
}
"#;
    let module = parser::parse(ir).unwrap();
    let mut data = [255, 1, 0, 99];
    let before = data;
    for i in 0..3 {
        assert_eq!(
            interpreter::run_with_buffer(&module, "check", &mut data, &[i], 500),
            Ok(before[i as usize] as u64)
        );
        assert_eq!(data, before);
    }
    assert_eq!(
        interpreter::run_with_buffer(&module, "check", &mut [0], &[0], 500),
        Ok(0)
    );
    assert!(interpreter::run_with_buffer(&module, "check", &mut data, &[3], 500).is_err());
    assert!(interpreter::run_with_buffer(&module, "check", &mut data[..2], &[0], 500).is_err());
    assert!(interpreter::run_with_buffer(&module, "check", &mut data, &[0], 2).is_err());
    for bad in [
        "i64 @strdup(ptr)",
        "ptr @strdup(i64)",
        "ptr @strdup(ptr, ...)",
        "fastcc ptr @strdup(ptr)",
    ] {
        assert!(parser::parse(&ir.replace("ptr @strdup(ptr)", bad)).is_err());
    }
    let fail = parser::parse(&format!(
        "{ir}define ptr @malloc(i64 %n) {{\n ret ptr null\n}}"
    ))
    .unwrap();
    assert_eq!(
        interpreter::run_with_buffer(&fail, "check", &mut data, &[0], 500),
        Ok(17)
    );
}

#[test]
fn pointer_vector_equality_preserves_lane_order() {
    let ir = "define i8 @mask(ptr %p, i64 %index) {
        %v = insertelement <4 x ptr> zeroinitializer, ptr %p, i64 %index
        %mask = icmp eq <4 x ptr> %v, zeroinitializer
        %bits = bitcast <4 x i1> %mask to i4
        %result = zext i4 %bits to i8
        ret i8 %result
    }";
    for (predicate, null_mask) in [("eq", 15_u64), ("ne", 0)] {
        let mut m = parser::parse(&ir.replace("icmp eq", &format!("icmp {predicate}"))).unwrap();
        for optimized in [false, true] {
            if optimized {
                opt::promote(&mut m);
                opt::narrow_unsigned(&mut m);
                opt::fold(&mut m);
            }
            for i in 0..4 {
                assert_eq!(
                    interpreter::run_with_buffer(&m, "mask", &mut [1], &[i], 500),
                    Ok(null_mask ^ (1 << i))
                );
                assert_eq!(interpreter::run(&m, "mask", &[0, i], 500), Ok(null_mask));
            }
            assert!(interpreter::run_with_buffer(&m, "mask", &mut [1], &[4], 500).is_err());
        }
    }
    for bad in [
        ir.replace("icmp eq", "icmp ult"),
        ir.replace("icmp eq", "icmp sgt"),
        ir.replace("ptr %p, i64 %index\n", "i64 0, i64 %index\n"),
        ir.replace("icmp eq <4 x ptr>", "icmp eq <4 x i64>"),
        ir.replace("zeroinitializer, ptr %p", "poison, ptr %p")
            .replace("i64 %index\n", "i64 1\n"),
    ] {
        assert!(parser::parse(&bad).is_err(), "{bad}");
    }
}
