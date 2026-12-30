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
