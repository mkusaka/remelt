//! Interpret emitted scalar instruction sequences as bit-vector terms.
#![forbid(unsafe_code)]
use remelt::{
    Inst::*,
    Val::{self, *},
    opt, parser,
};

fn bv(x: u64, w: u32) -> String {
    format!("(_ bv{x} {w})")
}

fn lower(w: u32, op: &str, extra: &str, optimized: bool) -> String {
    let text = if let Some(vector) = extra.strip_prefix("lane:") {
        let (n, index) = vector.split_once(':').unwrap();
        let v = format!("<{n} x i{w}>");
        format!(
            "define i{w} @f(i{w} %x, i{w} %y, i{w} %k) {{
%a = insertelement {v} zeroinitializer, i{w} %x, i32 {index}
%b = insertelement {v} zeroinitializer, i{w} %y, i32 {index}
%v = call {v} @llvm.{op}.v{n}i{w}({v} %a, {v} %b)
%r = extractelement {v} %v, i32 {index}
ret i{w} %r
}}"
        )
    } else {
        format!(
            "define i{w} @f(i{w} %x, i{w} %y, i{w} %k) {{\n%r = call i{w} @llvm.{op}.i{w}(i{w} %x, i{w} %y{extra})\nret i{w} %r\n}}"
        )
    };
    let mut m = parser::parse(&text).unwrap();
    // Constant folding encodes both a false comparison and a zero
    // arithmetic result as select(true, 0, 0). Preserve the original
    // result width by SSA destination before rewriting.
    let comparisons: std::collections::BTreeSet<_> = m.functions[0].blocks[0]
        .iter()
        .filter_map(|ins| match ins {
            Cmp(d, ..) => Some(*d),
            _ => None,
        })
        .collect();
    if optimized {
        opt::promote(&mut m);
        opt::narrow_unsigned(&mut m);
        opt::fold(&mut m);
    }
    let f = &m.functions[0];
    assert_eq!(f.blocks.len(), 1);
    assert_eq!(f.args, [w, w, w]);
    assert_eq!(f.ret, w);
    let mut regs = vec![None; f.regs];
    for (i, s) in ["x", "y", "k"].iter().enumerate() {
        regs[i] = Some((w, s.to_string()));
    }
    let mut failure = Vec::new();
    let block = &f.blocks[0];
    for (pos, ins) in block.iter().enumerate() {
        let term = |v: Val, n: u32| match v {
            Imm(x) => {
                assert!(n == 64 || x < 1 << n);
                bv(x, n)
            }
            Reg(i) => {
                let (size, text) = regs[i].as_ref().expect("undefined register");
                assert_eq!(
                    *size, n,
                    "{op} {extra} {optimized} {ins:?} reg={i} block={block:?}"
                );
                text.clone()
            }
            Poison => panic!("literal poison"),
        };
        let (r, n, text) = match *ins {
            Bin(r, ref op, n, a, b) => {
                let (p, q) = (term(a, n), term(b, n));
                let value = match op.as_str() {
                    "add" | "sub" | "and" | "or" | "xor" => format!("(bv{op} {p} {q})"),
                    "urem" => {
                        // For a non-power-of-two width leave the residue as an
                        // arbitrary value in [0,w). Check the actual operands.
                        assert_eq!(n, w);
                        assert_eq!(a, Reg(2));
                        assert_eq!(b, Imm(u64::from(w)));
                        "residue".to_string()
                    }
                    "shl" | "lshr" => {
                        failure.push(format!("(bvuge {q} {})", bv(u64::from(n), n)));
                        format!("(bv{op} {p} {q})")
                    }
                    _ => panic!("unexpected binary {op}"),
                };
                (r, n, value)
            }
            Cmp(r, ref op, n, a, b) if matches!(op.as_str(), "slt" | "uge") => (
                r,
                1,
                format!("(ite (bv{op} {} {}) #b1 #b0)", term(a, n), term(b, n)),
            ),
            Select(r, Imm(1), Imm(0), Imm(0)) if comparisons.contains(&r) => {
                (r, 1, "#b0".to_string())
            }
            Select(r, c, x, y) => (
                r,
                w,
                format!("(ite (= {} #b1) {} {})", term(c, 1), term(x, w), term(y, w)),
            ),
            Cast(d, ref op, n, v, out) if op == "bitcast" && n == out => (d, n, term(v, n)),
            Guard(v) => {
                failure.push(format!("(= {} #b1)", term(v, 1)));
                continue;
            }
            Ret(Some(v)) => {
                assert_eq!(pos + 1, block.len());
                return format!(
                    "(or (distinct {} expected) {})",
                    term(v, w),
                    failure.join(" ")
                );
            }
            Nop => continue,
            _ => panic!("unexpected instruction {ins:?}"),
        };
        assert!(regs[r].replace((n, text)).is_none());
    }
    panic!("missing return")
}

fn main() {
    println!("(set-logic QF_BV)");
    let mut total = 0;
    for w in 1u32..=64 {
        println!("(push)");
        for name in ["x", "y", "k", "residue"] {
            println!("(declare-const {name} (_ BitVec {w}))");
        }
        let width = bv(u64::from(w), w);
        println!("(assert (bvult residue {width}))");
        let mut cases = vec![];
        let mut check = |op: &str, extra: &str, expected: String| {
            for mode in [false, true] {
                let mismatch = lower(w, op, extra, mode);
                cases.push(format!("(let ((expected {expected})) {mismatch})"));
                total += 1;
            }
        };
        for op in ["fshl", "fshr"] {
            for count in (0..=w).map(Some).chain([None]) {
                let (arg, n) = match count {
                    Some(c) => (c.to_string(), bv(u64::from(c % w), w)),
                    None if w.is_power_of_two() => ("%k".into(), format!("(bvurem k {width})")),
                    None => ("%k".into(), "residue".into()),
                };
                let shift = format!("((_ zero_extend {w}) {n})");
                let expected = if op == "fshl" {
                    format!(
                        "((_ extract {} {w}) (bvshl (concat x y) {shift}))",
                        2 * w - 1
                    )
                } else {
                    format!("((_ extract {} 0) (bvlshr (concat x y) {shift}))", w - 1)
                };
                check(op, &format!(", i{w} {arg}"), expected);
            }
        }
        for (op, math) in [("sadd.sat", "bvadd"), ("ssub.sat", "bvsub")] {
            let min = bv(1 << (w - 1), w);
            let max = bv((1 << (w - 1)) - 1, w);
            let value = format!("({math} ((_ sign_extend 1) x) ((_ sign_extend 1) y))");
            let expected = format!(
                "(let ((v {value})) (ite (bvslt v ((_ sign_extend 1) {min})) {min} (ite (bvsgt v ((_ sign_extend 1) {max})) {max} ((_ extract {} 0) v))))",
                w - 1
            );
            if matches!(w, 1 | 8 | 16 | 32 | 64) {
                for n in 1..=16 {
                    for i in 0..n {
                        check(op, &format!("lane:{n}:{i}"), expected.clone());
                    }
                }
            }
            check(op, "", expected);
        }
        check("expect", "", "x".into());
        check("expect.with.probability", ", double 0.75", "x".into());
        println!("(assert (or {}))\n(check-sat)\n(pop)", cases.join("\n"));
    }
    assert_eq!(total, 12064);
}
