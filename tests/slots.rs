#![forbid(unsafe_code)]

use remelt::{Inst, Val, interpreter::run, opt, parser::parse};
use std::fmt::Write;

#[test]
fn every_forwarded_load_matches_the_latest_private_store() {
    let mut state = 19337_u64;
    let mut next = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        state >> 16
    };
    for width in [1, 8, 16, 32, 64] {
        let mask = u64::MAX >> (64 - width);
        for _ in 0..64 {
            let mut text = format!("define i{width} @slots(i{width} %x, i{width} %y) {{\n");
            let args = [next(), next()];
            let mut last = [0; 5];
            for (slot, id) in last.iter_mut().enumerate() {
                *id = next() as usize % 2;
                writeln!(text, "%s{slot} = alloca i{width}").unwrap();
                writeln!(text, "store i{width} %{}, ptr %s{slot}", ["x", "y"][*id]).unwrap();
            }
            let mut reads = vec![];
            let mut expected = 0;
            let mut acc = "0".to_owned();
            for i in 0..32 {
                let slot = next() as usize % last.len();
                if next() & 1 == 0 {
                    let id = next() as usize % 2;
                    writeln!(text, "store i{width} %{}, ptr %s{slot}", ["x", "y"][id]).unwrap();
                    last[slot] = id;
                } else {
                    writeln!(text, "%v{i} = load i{width}, ptr %s{slot}").unwrap();
                    reads.push(last[slot]);
                    writeln!(text, "%a{i} = add i{width} {acc}, %v{i}").unwrap();
                    acc = format!("%a{i}");
                    expected = u64::wrapping_add(expected, args[last[slot]]) & mask;
                }
            }
            writeln!(text, "ret i{width} {acc}\n}}").unwrap();
            let module = parse(&text).unwrap();
            let mut promoted = module.clone();
            assert_eq!(opt::promote(&mut promoted), 42);
            let original = &module.functions[0].blocks[0];
            let rewritten = &promoted.functions[0].blocks[0];
            assert_eq!(original.len(), rewritten.len());
            let mut reads = reads.into_iter();
            for (before, after) in original.iter().zip(rewritten) {
                match before {
                    Inst::Alloca(..) | Inst::Store(..) => assert!(matches!(after, Inst::Nop)),
                    Inst::Load(d, ..) => {
                        let id = reads.next().unwrap();
                        assert!(
                            matches!(after, Inst::Select(dst,Val::Imm(1),Val::Reg(a),Val::Reg(b)) if dst == d && *a == id && *b == id)
                        );
                    }
                    _ => (),
                }
            }
            assert!(reads.next().is_none());
            for m in [&module, &promoted] {
                let cost = original.len() as u64;
                assert_eq!(run(m, "slots", &args, cost), Ok(expected));
                assert_eq!(run(m, "slots", &args, cost - 1), Err("out of fuel".into()));
            }
        }
    }
}

#[test]
fn equivalent_paths_and_adjacent_fields_preserve_fuel() {
    let original = parse(include_str!("fields.ll")).unwrap();
    let mut promoted = original.clone();
    assert_eq!(opt::promote(&mut promoted), 10);
    for x in 0..=255u64 {
        for y in [0, 17, 256, 0xffff] {
            for fuel in [0, 12, 13, 14] {
                let args = [x * 257, y];
                let actual = run(&promoted, "fields", &args, fuel);
                assert_eq!(run(&original, "fields", &args, fuel), actual);
                if fuel >= 13 {
                    assert_eq!(actual, Ok(((args[0] ^ y) + y) & 65535));
                } else {
                    assert_eq!(actual, Err("out of fuel".into()));
                }
            }
        }
    }
}

#[test]
fn ambiguous_or_invalid_fields_abort_the_entire_plan() {
    let source = include_str!("fields.ll");
    for text in [
        source.replace("ptr %p, i64 2", "ptr %p, i64 1"),
        source.replace("ptr %p, i64 2", "ptr %p, i64 6"),
        source.replace("ptr %q, i64 -1", "ptr %q, i64 -9"),
        source.replace("ptr %p, i64 2", "ptr %p, i16 %x"),
        source.replace("store i16 %y, ptr %alias", "store i8 1, ptr %alias"),
        source.replace("store i16 %x, ptr %p", "store i16 %x, ptr %a"),
        source.replace(
            "ret i16 %answer",
            "%id = ptrtoint ptr %alias to i64\n  %lo = trunc i64 %id to i16\n  ret i16 %lo",
        ),
    ] {
        let mut m = parse(&text).unwrap();
        let before = format!("{m:?}");
        assert_eq!(opt::promote(&mut m), 0, "{text}");
        assert_eq!(format!("{m:?}"), before);
    }
}
