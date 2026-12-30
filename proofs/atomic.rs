//! Symbolically execute the real decoder's single-location atomic lowerings.
#![forbid(unsafe_code)]
use remelt::{
    Inst::*,
    Val::{self, *},
    opt, parser,
};
use std::fmt::Write;

fn constant(v: u64, w: u32) -> String {
    format!("(_ bv{v} {w})")
}

fn simulate(text: &str, w: u32, optimized: bool) -> (String, String) {
    let mut m = parser::parse(text).unwrap();
    if optimized {
        opt::promote(&mut m);
        opt::narrow_unsigned(&mut m);
        opt::fold(&mut m);
    }
    let f = &m.functions[0];
    assert_eq!(f.blocks.len(), 1);
    let mut regs = vec![None; f.regs];
    for (i, name) in ["x", "y"].iter().take(f.args.len() - 1).enumerate() {
        regs[i + 1] = Some((w, name.to_string()));
    }
    let mut memory = "old".to_string();
    let block = &f.blocks[0];
    for (pos, inst) in block.iter().enumerate() {
        let value = |v: Val, n: u32| match v {
            Imm(x) => constant(x, n),
            Reg(id) => {
                let (width, term) = regs[id].as_ref().expect("undefined register");
                assert_eq!(*width, n);
                term.clone()
            }
            Poison => panic!("unexpected poison"),
        };
        let (dst, n, term) = match *inst {
            Load(d, n, Reg(0)) if n == w => (d, n, memory.clone()),
            Store(n, v, Reg(0)) if n == w => {
                memory = value(v, n);
                continue;
            }
            Cmp(d, ref op, n, a, b) if op == "eq" && n == w => (
                d,
                1,
                format!("(ite (= {} {}) #b1 #b0)", value(a, w), value(b, w)),
            ),
            Cmp(d, ref op, n, a, b) if matches!(op.as_str(), "uge" | "ugt") && n == w => (
                d,
                1,
                format!("(ite (bv{op} {} {}) #b1 #b0)", value(a, w), value(b, w)),
            ),
            Bin(d, ref op, 1, a, b) if op == "or" => {
                (d, 1, format!("(bvor {} {})", value(a, 1), value(b, 1)))
            }
            Select(d, c, a, b) => (
                d,
                w,
                format!(
                    "(ite (= {} #b1) {} {})",
                    value(c, 1),
                    value(a, w),
                    value(b, w)
                ),
            ),
            Cast(d, ref op, n, v, out) if op == "bitcast" && n == out => (d, n, value(v, n)),
            Bin(d, ref op, n, a, b) if n == w => {
                let (p, q) = (value(a, n), value(b, n));
                let s = match op.as_str() {
                    "add" | "sub" | "and" | "or" | "xor" => format!("(bv{op} {p} {q})"),
                    "smin" | "umin" | "smax" | "umax" => {
                        let order = if op.ends_with("min") { "lt" } else { "gt" };
                        format!("(ite (bv{}{order} {p} {q}) {p} {q})", &op[..1])
                    }
                    _ => panic!("unsupported {op}"),
                };
                (d, n, s)
            }
            Ret(Some(v)) => {
                assert_eq!(pos + 1, block.len());
                return (value(v, f.ret), memory);
            }
            Nop => continue,
            _ => panic!("unexpected instruction {inst:?}"),
        };
        assert!(regs[dst].replace((n, term)).is_none());
    }
    panic!("missing return")
}

fn main() {
    println!("(set-logic QF_BV)");
    let mut count = 0;
    for w in [8, 16, 32, 64] {
        println!("(push)");
        for name in ["old", "x", "y"] {
            println!("(declare-const {name} (_ BitVec {w}))");
        }
        let mut cases = String::new();
        let mut check = |body: String, ret: u32, expected: &str, next: &str| {
            let text = format!(
                "define i{ret} @probe(ptr %p, i{w} %x, i{w} %y) {{\n{body}\nret i{ret} %r\n}}"
            );
            let mut cases_by_type = vec![text.clone()];
            let exchange = body.contains("atomicrmw xchg ");
            let memory =
                exchange || body.contains("load atomic ") || body.contains("store atomic ");
            if w == 64 && (memory || body.contains("cmpxchg ")) {
                cases_by_type.push(text.replace("i64", "ptr"));
            }
            if memory && matches!(w, 32 | 64) {
                cases_by_type
                    .push(text.replace(&format!("i{w}"), if w == 32 { "float" } else { "double" }));
            }
            for text in cases_by_type {
                for mode in [false, true] {
                    let (value, store) = simulate(&text, w, mode);
                    writeln!(
                        cases,
                        " (distinct {value} {expected}) (distinct {store} {next})"
                    )
                    .unwrap();
                    count += 1;
                }
            }
        };
        for order in ["monotonic", "acquire", "release", "acq_rel", "seq_cst"] {
            for op in [
                "xchg",
                "add",
                "sub",
                "and",
                "or",
                "xor",
                "nand",
                "min",
                "max",
                "umin",
                "umax",
                "uinc_wrap",
                "udec_wrap",
            ] {
                let expected = match op {
                    "xchg" => "x".to_string(),
                    "uinc_wrap" => format!(
                        "(ite (bvult old x) (bvadd old {}) {})",
                        constant(1, w),
                        constant(0, w)
                    ),
                    "udec_wrap" => format!(
                        "(ite (and (bvule old x) (distinct old {})) (bvsub old {}) x)",
                        constant(0, w),
                        constant(1, w)
                    ),
                    "nand" => "(bvnot (bvand x old))".to_string(),
                    "sub" => "(bvadd old (bvneg x))".to_string(),
                    "add" | "and" | "or" | "xor" => format!("(bv{op} x old)"),
                    _ => {
                        let bias = constant(if op.starts_with('u') { 0 } else { 1 << (w - 1) }, w);
                        let branches = if op.ends_with("min") {
                            "x old"
                        } else {
                            "old x"
                        };
                        format!("(ite (bvult (bvxor x {bias}) (bvxor old {bias})) {branches})")
                    }
                };
                check(
                    format!("%r = atomicrmw {op} ptr %p, i{w} %x {order}"),
                    w,
                    "old",
                    &expected,
                );
            }
            for failure in ["monotonic", "acquire", "seq_cst"] {
                if failure == "acquire" && !matches!(order, "acquire" | "acq_rel" | "seq_cst")
                    || failure == "seq_cst" && order != "seq_cst"
                {
                    continue;
                }
                for (field, ret, expected) in
                    [(0, w, "old"), (1, 1, "(ite (distinct x old) #b0 #b1)")]
                {
                    let body = format!(
                        "%pair = cmpxchg ptr %p, i{w} %x, i{w} %y {order} {failure}\n%r = extractvalue {{ i{w}, i1 }} %pair, {field}"
                    );
                    let weak = body.replace("cmpxchg ptr", "cmpxchg weak ptr");
                    check(body, ret, expected, "(ite (distinct x old) old y)");
                    check(weak, ret, expected, "(ite (distinct x old) old y)");
                }
            }
        }
        for order in ["acquire", "release", "acq_rel", "seq_cst"] {
            check(
                format!("fence {order}\n%r = load i{w}, ptr %p"),
                w,
                "old",
                "old",
            );
        }
        for order in ["unordered", "monotonic", "acquire", "seq_cst"] {
            check(
                format!("%r = load atomic i{w}, ptr %p {order}, align {}", w / 8),
                w,
                "old",
                "old",
            );
        }
        for order in ["unordered", "monotonic", "release", "seq_cst"] {
            check(
                format!(
                    "store atomic i{w} %x, ptr %p {order}, align {}\n%r = load i{w}, ptr %p",
                    w / 8
                ),
                w,
                "x",
                "x",
            );
        }
        println!("(assert (or {cases}))\n(check-sat)\n(pop)");
    }
    assert_eq!(count, 1054);
}
