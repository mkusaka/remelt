#![forbid(unsafe_code)]
use remelt::{codegen::generate, interpreter::run, opt, parser::parse};
const IR: &str = include_str!("new_ir/address.ll");
#[test]
fn address_index_keeps_signed_distances() {
    for source in [
        IR.to_string(),
        IR.replace(
            "%b = ptrtoaddr ptr %q",
            "%r = addrspacecast ptr %q to ptr addrspace(1)\n  %b = ptrtoaddr ptr addrspace(1) %r",
        ),
    ] {
        let mut m = parse(&source).unwrap();
        for _ in 0..2 {
            for n in -4096i32..=4096 {
                let base = 0xffff_fffe_0000_1000;
                assert_eq!(
                    run(&m, "distance", &[base, n as u32 as u64], 100),
                    Ok(n as u64)
                );
            }
            generate(&m).unwrap();
            opt::fold(&mut m);
        }
    }
}
#[test]
fn address_index_needs_an_integral_full_width_layout() {
    for bad in [
        IR.replace("p:64:64", "p:64:64:64:32"),
        IR.replace("to i64", "to i32"),
        IR.replace("ptrtoaddr ptr %p", "ptrtoaddr i32 %n"),
        IR.replace("e-p:", "e-ni:1-p:"),
        IR.replace("target datalayout", "; target datalayout"),
        IR.replace("target triple", "; target triple"),
    ] {
        assert!(parse(&bad).is_err(), "{bad}");
    }
}

const FIELDS: &str = include_str!("new_ir/fields.ll");

#[test]
fn byte_fields_track_ranges_before_offset_narrowing() {
    let mut m = parse(FIELDS).unwrap();
    for _ in 0..2 {
        for n in 0..256u32 {
            let x = u64::from(n.wrapping_mul(0x9e3779b9));
            let v = u64::from(n ^ 0x5a);
            assert_eq!(run(&m, "floats", &[x], 128), Ok(x));
            for k in (0..=32u64).chain([256, 0x80000000, 0xffffffff]) {
                let a = run(&m, "bits", &[x, v, k], 128);
                let b = run(&m, "extract", &[x, k], 128);
                let safe = run(&m, "safe", &[x, v, k], 128);
                if k <= 24 {
                    let expected = (x & !(255 << k)) | (v << k);
                    assert_eq!(a, Ok(expected));
                    assert_eq!(safe, a);
                    assert_eq!(b, Ok((x >> k) & 255));
                } else {
                    assert!(a.is_err() && b.is_err());
                    assert_eq!(safe, Ok(x));
                }
            }
        }
        generate(&m).unwrap();
        opt::fold(&mut m);
    }
}

#[test]
fn byte_fields_keep_distinct_types() {
    for bad in [
        FIELDS.replace("bitinsert b32", "bitinsert i32"),
        FIELDS.replace("bitextract i8, b32", "bitextract i8, b16"),
        FIELDS.replace("i32 %off", "i16 %off"),
        FIELDS.replace("b32", "b0"),
        FIELDS.replace("bitcast i32 %x to b32", "bitcast i32 %x to b64"),
    ] {
        assert!(parse(&bad).is_err());
    }
}

#[test]
fn address_reads_reject_negative_offsets_but_gep_can_recover() {
    let mut ir = IR.to_owned();
    ir.push_str(
        r#"
define i64 @cross(ptr %p, i32 %n) {
  %q = getelementptr i8, ptr %p, i32 %n
  %r = addrspacecast ptr %q to ptr addrspace(1)
  %b = ptrtoaddr ptr addrspace(1) %r to i64
  ret i64 %b
}
define i64 @back(ptr %p) {
  %q = getelementptr i8, ptr %p, i32 -1
  %r = addrspacecast ptr %q to ptr addrspace(1)
  %s = getelementptr i8, ptr addrspace(1) %r, i32 1
  %b = ptrtoaddr ptr addrspace(1) %s to i64
  ret i64 %b
}
"#,
    );
    let mut m = parse(&ir).unwrap();
    for _ in 0..2 {
        for id in [0, 1, 0x8000_0000, u32::MAX] {
            let base = u64::from(id) << 32;
            let minus_one = u64::from(u32::MAX);
            let minimum = 1 << 31;
            let maximum = minimum - 1;
            for args in [[base, minus_one], [base, minimum]] {
                for name in ["distance", "cross"] {
                    assert_eq!(
                        run(&m, name, &args, 100),
                        Err("negative address offset".into())
                    );
                }
            }
            assert_eq!(
                run(&m, "distance", &[base | minus_one, 1], 100),
                Err("negative address offset".into())
            );
            assert_eq!(
                run(&m, "distance", &[base + 1, minus_one], 100),
                Ok(u64::MAX)
            );
            assert_eq!(run(&m, "cross", &[base, maximum], 100), Ok(base + maximum));
            assert_eq!(run(&m, "back", &[base], 100), Ok(base));
        }
        let emitted = generate(&m).unwrap();
        assert!(emitted.contains("cast(\"ptrtoaddr\", 64,"));
        opt::promote(&mut m);
        opt::narrow_unsigned(&mut m);
        opt::fold(&mut m);
    }
}

#[test]
fn poison_address_is_checked_only_when_consumed() {
    let source = format!(
        "{IR}\ndefine i64 @choose(i1 %bad, i1 %read, ptr %p) {{\n\
         %q = select i1 %bad, ptr poison, ptr %p\n\
         %n = ptrtoaddr ptr %q to i64\n\
         %v = select i1 %read, i64 %n, i64 7\n\
         ret i64 %v\n}}"
    );
    let mut m = parse(&source).unwrap();
    for _ in 0..2 {
        assert_eq!(run(&m, "choose", &[1, 0, 42], 100), Ok(7));
        assert_eq!(run(&m, "choose", &[0, 1, 42], 100), Ok(42));
        assert_eq!(
            run(&m, "choose", &[1, 1, 42], 100),
            Err("poison consumed".into())
        );
        opt::fold(&mut m);
    }
}

#[test]
fn high_multiply_intrinsics_keep_lane_boundaries_and_poison() {
    let ir = include_str!("new_ir/products.ll");
    for bad in [
        ir.replace("umulh.i64", "umulh.i063"),
        ir.replace("smulh.v2i32", "smulh.v2i16"),
        ir.replace("call i64", "call fastcc i64"),
    ] {
        assert!(parse(&bad).is_err());
    }
    let mut m = parse(ir).unwrap();
    for _ in 0..2 {
        for (name, expected) in [
            ("signed_high", 1),
            ("unsigned_high", u64::MAX - 1),
            ("signed_pair", 0),
            ("unsigned_pair", 0xffff_fffe_ffff_fffe),
        ] {
            let args = if name.starts_with("signed") {
                [1 << 63, u64::MAX - 2]
            } else {
                [u64::MAX; 2]
            };
            assert_eq!(run(&m, name, &args, 128), Ok(expected), "{name}");
        }
        opt::fold(&mut m);
    }
    for op in ["smulh", "umulh"] {
        let mut m=parse(&format!("define i8 @f(i1 %choose,i1 %use) {{\n %a = select i1 %choose, i8 poison, i8 1\n %p = call i8 @llvm.{op}.i8(i8 %a,i8 2)\n %r = select i1 %use, i8 %p, i8 5\n ret i8 %r\n}}")).unwrap();
        for _ in 0..2 {
            assert_eq!(run(&m, "f", &[1, 0], 128), Ok(5));
            assert_eq!(run(&m, "f", &[0, 1], 128), Ok(0));
            assert!(run(&m, "f", &[1, 1], 128).is_err());
            opt::fold(&mut m);
        }
    }
}

#[test]
fn byte_merges_retain_width_and_type() {
    let mut m = parse(FIELDS).unwrap();
    for _ in 0..2 {
        for x in [0, 1, 0x12345678, 0xffffffff] {
            for y in [0, 1, 0x12345678, 0xffffffff] {
                let expected = if x == y {
                    (x & !0xff00) | 256
                } else {
                    x.min(y)
                };
                assert_eq!(run(&m, "choose", &[x, y], 128), Ok(expected));
            }
        }
        opt::fold(&mut m);
    }
    for bad in ["i32", "b16"] {
        assert!(parse(&FIELDS.replace("phi b32", &format!("phi {bad}"))).is_err());
        assert!(
            parse(&FIELDS.replace(", b32 %b\n  %same", &format!(", {bad} %b\n  %same"))).is_err()
        );
    }
}
