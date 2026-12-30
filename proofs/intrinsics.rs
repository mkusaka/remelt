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
        let (ty, suffix) = match (op, w) {
            ("copysign" | "fabs", 32) => ("float".into(), "f32".into()),
            ("copysign" | "fabs", 64) => ("double".into(), "f64".into()),
            _ => (format!("i{w}"), format!("i{w}")),
        };
        let v = format!("<{n} x {ty}>");
        let other = if op == "fabs" {
            String::new()
        } else {
            format!(", {v} %b")
        };
        format!(
            "define {ty} @f({ty} %x, {ty} %y, {ty} %k) {{
%a = insertelement {v} zeroinitializer, {ty} %x, i32 {index}
%b = insertelement {v} zeroinitializer, {ty} %y, i32 {index}
%v = call {v} @llvm.{op}.v{n}{suffix}({v} %a{other})
%r = extractelement {v} %v, i32 {index}
ret {ty} %r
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

// Check the actual lowered SSA of every selected vector position against
// the scalar operation on a distinct symbolic argument. No lane can be
// replaced by its neighbour, duplicated or changed to a different opcode.
fn unary_routes(sparse: bool) {
    use std::fmt::Write;
    let mut checked = 0;
    let mut missing = 0;
    for w in [1u32, 8, 16, 32, 64] {
        for op in ["abs", "ctpop", "cttz", "ctlz", "bswap", "bitreverse"] {
            if op == "bswap" && w < 16 {
                continue;
            }
            let flag = if matches!(op, "abs" | "cttz" | "ctlz") {
                ", i1 false"
            } else {
                ""
            };
            for n in 1..=16 {
                let ty = format!("<{n} x i{w}>");
                let params = (0..n)
                    .map(|i| format!("i{w} %a{i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                // Leave every other lane missing, then reverse the pattern.
                // Each output must still refer to its original argument.
                for parity in 0..if sparse { 2 } else { 1 } {
                    let mut prefix = format!("define i{w} @f({params}) {{\n");
                    let live = |i: usize| !sparse || i % 2 == parity;
                    let mut prev = String::from(if sparse { "poison" } else { "zeroinitializer" });
                    for i in (0..n).filter(|&i| live(i)) {
                        writeln!(
                            prefix,
                            "%x{i} = insertelement {ty} {prev}, i{w} %a{i}, i32 {i}"
                        )
                        .unwrap();
                        prev = format!("%x{i}");
                    }
                    writeln!(
                        prefix,
                        "%y = call {ty} @llvm.{op}.v{n}i{w}({ty} {prev}{flag})"
                    )
                    .unwrap();
                    for i in 0..n {
                        let text = format!(
                            "{prefix}%r = extractelement {ty} %y, i32 {i}\nret i{w} %r\n}}"
                        );
                        if !live(i) {
                            let error = parser::parse(&text).unwrap_err();
                            assert!(error.ends_with("observed poison vector lane"), "{error}");
                            missing += 1;
                            continue;
                        }
                        let mut m = parser::parse(&text).unwrap();
                        for optimized in [false, true] {
                            if optimized {
                                opt::promote(&mut m);
                                opt::narrow_unsigned(&mut m);
                                opt::fold(&mut m);
                            }
                            let f = &m.functions[0];
                            assert_eq!(f.args, vec![w; n]);
                            assert_eq!(f.ret, w);
                            assert_eq!(f.blocks.len(), 1);
                            let mut terms = vec![None; f.regs];
                            let mut seen = 0;
                            for step in &f.blocks[0] {
                                match step {
                                    Unary(d, name, width, Reg(a)) => {
                                        assert_eq!((name.as_str(), *width), (op, w));
                                        assert!(*a < n && live(*a));
                                        assert!(*d >= n && terms[*d].replace(*a).is_none());
                                        seen += 1;
                                    }
                                    Cast(d, name, width, Reg(a), out) if name == "bitcast" => {
                                        assert_eq!((*width, *out), (w, w));
                                        let value = terms[*a].unwrap();
                                        assert!(*d >= n && terms[*d].replace(value).is_none());
                                    }
                                    Nop | Ret(Some(Reg(_))) => (),
                                    _ => panic!("unexpected unary lowering {op} {step:?}"),
                                }
                            }
                            assert_eq!(seen, (0..n).filter(|&i| live(i)).count());
                            let Some(Ret(Some(Reg(r)))) = f.blocks[0].last() else {
                                panic!("missing return")
                            };
                            assert_eq!(terms[*r], Some(i));
                            checked += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(checked, 7616);
    assert_eq!(missing, if sparse { 3808 } else { 0 });
}

// Check the exact route separately from the existing residue assumptions.
// A normalized comparison produces the register value 0 or 1 at every width.
fn comparisons() {
    let mut checked = 0;
    for w in 1..=64 {
        println!("(push)\n(declare-const x (_ BitVec {w}))\n(declare-const y (_ BitVec {w}))");
        let mut cases = Vec::new();
        for (op, prefix) in [("scmp", "s"), ("ucmp", "u")] {
            for out in 2..=64 {
                let ir = format!(
                    "define i{out} @f(i{w} %x, i{w} %y) {{\n%r = call i{out} @llvm.{op}.i{out}.i{w}(i{w} %x, i{w} %y)\nret i{out} %r\n}}"
                );
                let mut m = parser::parse(&ir).unwrap();
                for optimized in [false, true] {
                    if optimized {
                        opt::promote(&mut m);
                        opt::narrow_unsigned(&mut m);
                        opt::fold(&mut m);
                    }
                    let f = &m.functions[0];
                    assert_eq!(f.args, [w, w]);
                    assert_eq!(f.ret, out);
                    assert_eq!(f.blocks.len(), 1);
                    let [
                        Cmp(a, lt, n, Reg(0), Reg(1)),
                        Cmp(b, ne, k, Reg(0), Reg(1)),
                        Select(r, Reg(c), Imm(mask), Reg(d)),
                        Ret(Some(Reg(v))),
                    ] = f.blocks[0].as_slice()
                    else {
                        panic!("{:?}", f.blocks)
                    };
                    assert_eq!((*n, *k), (w, w));
                    assert_eq!(lt, &format!("{prefix}lt"));
                    assert_eq!(ne, "ne");
                    assert_eq!((a, b, r), (c, d, v));
                    assert!(a != b && a != r && b != r && *a >= 2 && *b >= 2 && *r >= 2);
                    let neg = bv(*mask, out);
                    let zero = bv(0, out);
                    let one = bv(1, out);
                    cases.push(format!("(distinct (ite (bv{lt} x y) {neg} (ite (distinct x y) {one} {zero})) (bvsub (ite (bv{prefix}gt x y) {one} {zero}) (ite (bv{prefix}gt y x) {one} {zero})))"));
                    checked += 1;
                }
            }
        }
        println!("(assert (or {}))\n(check-sat)\n(pop)", cases.join("\n"));
    }
    assert_eq!(checked, 16128);
}

fn comparison_routes() {
    use std::fmt::Write;
    let mut checked = 0;
    for w in [1u32, 8, 16, 32, 64] {
        for out in [8u32, 16, 32, 64] {
            for (op, pred) in [("scmp", "slt"), ("ucmp", "ult")] {
                for n in 1..=16 {
                    let params = (0..2 * n)
                        .map(|i| format!("i{w} %a{i}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let mut ir = format!("define i{out} @f({params}) {{\n");
                    let input = format!("<{n} x i{w}>");
                    let output = format!("<{n} x i{out}>");
                    for side in 0..2 {
                        let mut prev = "zeroinitializer".to_string();
                        for lane in 0..n {
                            let k = side * n + lane;
                            writeln!(
                                ir,
                                "%v{k} = insertelement {input} {prev}, i{w} %a{k}, i32 {lane}"
                            )
                            .unwrap();
                            prev = format!("%v{k}");
                        }
                    }
                    writeln!(ir,"%y = call {output} @llvm.{op}.v{n}i{out}.v{n}i{w}({input} %v{}, {input} %v{})",n-1,2*n-1).unwrap();
                    for lane in 0..n {
                        let text = format!(
                            "{ir}%r = extractelement {output} %y, i32 {lane}\nret i{out} %r\n}}"
                        );
                        let mut m = parser::parse(&text).unwrap();
                        for optimized in [false, true] {
                            if optimized {
                                opt::promote(&mut m);
                                opt::narrow_unsigned(&mut m);
                                opt::fold(&mut m);
                            }
                            let f = &m.functions[0];
                            assert_eq!(f.args, vec![w; 2 * n]);
                            assert_eq!(f.ret, out);
                            assert_eq!(f.blocks.len(), 1);
                            let mut terms = vec![None; f.regs];
                            let mut seen = 0;
                            for inst in &f.blocks[0] {
                                let (dst, term) = match inst {
                                    Cmp(d, name, bits, Reg(a), Reg(b)) => {
                                        assert_eq!(*bits, w);
                                        assert!(*a < n && *b == n + *a);
                                        assert!(name == pred || name == "ne");
                                        (*d, (*a, name.as_str()))
                                    }
                                    Select(d, Reg(c), Imm(neg), Reg(ne)) => {
                                        assert_eq!(*neg, u64::MAX >> (64 - out));
                                        let (i, tag) = terms[*c].unwrap();
                                        assert_eq!(tag, pred);
                                        assert_eq!(terms[*ne], Some((i, "ne")));
                                        seen += 1;
                                        (*d, (i, "result"))
                                    }
                                    Cast(d, name, bits, Reg(src), dest) if name == "bitcast" => {
                                        assert_eq!((*bits, *dest), (out, out));
                                        (*d, terms[*src].unwrap())
                                    }
                                    Nop | Ret(Some(Reg(_))) => continue,
                                    _ => panic!("unexpected comparison lowering {inst:?}"),
                                };
                                assert!(dst >= 2 * n && terms[dst].replace(term).is_none());
                            }
                            assert_eq!(seen, n);
                            let Some(Ret(Some(Reg(r)))) = f.blocks[0].last() else {
                                panic!("missing return")
                            };
                            assert_eq!(terms[*r], Some((lane, "result")));
                            checked += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(checked, 10880);
}

// A single defined comparison lane controls two independent symbolic bytes.
// Check predicate identity and operand order, then quantify over either result.
// The only allowed index tests are equality to 0 or 1, so 2 covers all others.
fn partial_routes() {
    let mut checked = 0;
    let ints = "eq ne sgt sge slt sle ugt uge ult ule";
    let floats = "false oeq ogt oge olt ole one ord uno ueq ugt uge ult ule une true";
    for (ty, width, prefix, predicates) in [
        ("i32", 32, "", ints),
        ("i64", 64, "", ints),
        ("float", 32, "f", floats),
        ("double", 64, "f", floats),
        ("ptr", 64, "p", "eq ne"),
    ] {
        let op = if prefix == "f" { "fcmp" } else { "icmp" };
        for pred in predicates.split_whitespace() {
            for lane in 0..2 {
                for (left, right) in [("poison", "%other"), ("%other", "poison")] {
                    let ir = format!(
                        "define i8 @f({ty} %a, {ty} %b, {ty} %c, i8 %yes, i8 %no, i32 %ix) {{
%other = insertelement <2 x {ty}> poison, {ty} %c, i32 {}
%x = insertelement <2 x {ty}> {left}, {ty} %a, i32 {lane}
%y = insertelement <2 x {ty}> {right}, {ty} %b, i32 {lane}
%m = {op} {pred} <2 x {ty}> %x, %y
%t = insertelement <2 x i8> zeroinitializer, i8 %yes, i32 {lane}
%f = insertelement <2 x i8> zeroinitializer, i8 %no, i32 {lane}
%v = select <2 x i1> %m, <2 x i8> %t, <2 x i8> %f
%r = extractelement <2 x i8> %v, i32 %ix
ret i8 %r
}}",
                        1 - lane
                    );
                    let mut m = parser::parse(&ir).unwrap();
                    for optimized in [false, true] {
                        if optimized {
                            opt::promote(&mut m);
                            opt::narrow_unsigned(&mut m);
                            opt::fold(&mut m);
                        }
                        let f = &m.functions[0];
                        assert_eq!(f.args, [width, width, width, 8, 8, 32]);
                        assert_eq!(f.ret, 8);
                        assert_eq!(f.blocks.len(), 1);
                        for bit in [0, 1] {
                            for index in 0..=2 {
                                let mut regs = vec![None; f.regs];
                                regs[3] = Some(Reg(3));
                                regs[4] = Some(Reg(4));
                                let mut trapped = false;
                                let mut result = None;
                                for inst in &f.blocks[0] {
                                    let read = |v| match v {
                                        Imm(_) => v,
                                        Reg(i) => regs[i].unwrap(),
                                        Poison => panic!("unresolved poison"),
                                    };
                                    assert!(result.is_none());
                                    let (dst, value) = match *inst {
                                        Nop => continue,
                                        Cmp(d, ref name, w, Reg(0), Reg(1)) => {
                                            assert_eq!(*name, format!("{prefix}{pred}"));
                                            assert_eq!(w, width);
                                            (d, Imm(bit))
                                        }
                                        Cmp(d, ref name, 64, Reg(5), Imm(i @ 0..=1))
                                            if name == "eq" =>
                                        {
                                            (d, Imm(u64::from(i == index)))
                                        }
                                        Select(d, c, a, b) => (
                                            d,
                                            match read(c) {
                                                Imm(1) => read(a),
                                                Imm(0) => read(b),
                                                _ => panic!("invalid selection"),
                                            },
                                        ),
                                        Guard(c) => {
                                            let Imm(flag @ 0..=1) = read(c) else {
                                                panic!("invalid guard")
                                            };
                                            trapped |= flag == 1;
                                            continue;
                                        }
                                        Ret(Some(v)) => {
                                            result = Some(read(v));
                                            continue;
                                        }
                                        _ => panic!("unexpected partial comparison {inst:?}"),
                                    };
                                    assert!(dst >= 6 && regs[dst].replace(value).is_none());
                                }
                                assert_eq!(trapped, index != lane);
                                let value = result.unwrap();
                                if !trapped {
                                    assert_eq!(value, if bit == 1 { Reg(3) } else { Reg(4) });
                                }
                            }
                        }
                        checked += 1;
                    }
                }
            }
        }
    }
    assert_eq!(checked, 432);
}

fn main() {
    partial_routes();
    comparison_routes();
    unary_routes(false);
    unary_routes(true);
    println!("(set-logic QF_BV)");
    comparisons();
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
        if matches!(w, 32 | 64) {
            // Use raw bit slices so NaN payloads and signed zeros are covered.
            let magnitude = format!("((_ extract {} 0) x)", w - 2);
            let sign = format!("((_ extract {0} {0}) y)", w - 1);
            for n in 1..=16 {
                for i in 0..n {
                    let lane = format!("lane:{n}:{i}");
                    check("fabs", &lane, format!("(concat #b0 {magnitude})"));
                    check("copysign", &lane, format!("(concat {sign} {magnitude})"));
                }
            }
        }
        check("expect", "", "x".into());
        check("expect.with.probability", ", double 0.75", "x".into());
        println!("(assert (or {}))\n(check-sat)\n(pop)", cases.join("\n"));
    }
    assert_eq!(total, 13152);
}
