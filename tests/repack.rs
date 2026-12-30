#![forbid(unsafe_code)]
// Each symbolic bit is zero or one named input bit. Reject mixing two
// variables, so OR, truncation and zero extension are exact here.
use remelt::{Inst, Val::*, parser};

fn check(src: usize, dst: usize, width: usize, lane: usize, from_scalar: bool, to_scalar: bool) {
    let a = width / src;
    let b = width / dst;
    let args = (0..src).map(|i| format!("i{a} %x{i}")).collect::<Vec<_>>();
    let mut ir = format!("define i{b} @f({}) {{\n", args.join(", "));
    let mut source = format!("i{a} %x0");
    if !from_scalar {
        source = format!("<{src} x i{a}>");
        for (i, arg) in args.iter().enumerate() {
            let prev = if i == 0 {
                "poison".into()
            } else {
                format!("%v{}", i - 1)
            };
            ir.push_str(&format!(
                "%v{i} = insertelement {source} {prev}, {arg}, i32 {i}\n"
            ));
        }
        source += &format!(" %v{}", src - 1);
    }
    if to_scalar {
        ir.push_str(&format!("%out = bitcast {source} to i{b}\n"));
    } else {
        let target = format!("<{dst} x i{b}>");
        ir.push_str(&format!(
            "%r = bitcast {source} to {target}\n%out = extractelement {target} %r, i32 {lane}\n"
        ));
    }
    ir.push_str(&format!("ret i{b} %out\n}}"));
    let m = parser::parse(&ir).unwrap_or_else(|e| panic!("{ir}: {e}"));
    let f = &m.functions[0];
    let mut bits = vec![[None; 64]; f.regs];
    for (r, reg) in bits[..src].iter_mut().enumerate() {
        for (i, bit) in reg[..a].iter_mut().enumerate() {
            *bit = Some(r * a + i);
        }
    }
    for inst in &f.blocks[0] {
        match inst {
            Inst::Nop => (),
            Inst::Cast(d, op, from, Reg(x), to)
                if matches!(op.as_str(), "bitcast" | "zext" | "trunc") =>
            {
                let n = (*from).min(*to) as usize;
                let input = bits[*x];
                bits[*d][..n].copy_from_slice(&input[..n]);
            }
            Inst::Bin(d, op, w, Reg(x), Imm(n)) if matches!(op.as_str(), "shl" | "lshr") => {
                let w = *w as usize;
                let n = *n as usize;
                assert!(n < w);
                let input = bits[*x];
                if op == "shl" {
                    bits[*d][n..w].copy_from_slice(&input[..w - n]);
                } else {
                    bits[*d][..w - n].copy_from_slice(&input[n..w]);
                }
            }
            Inst::Bin(d, op, w, Reg(x), Reg(y)) if op == "or" => {
                for i in 0..*w as usize {
                    let (a, b) = (bits[*x][i], bits[*y][i]);
                    assert!(a.is_none() || b.is_none());
                    bits[*d][i] = a.or(b);
                }
            }
            Inst::Ret(Some(Reg(x))) => {
                for (i, bit) in bits[*x][..b].iter().enumerate() {
                    assert_eq!(*bit, Some(lane * b + i), "{ir}");
                }
                return;
            }
            _ => panic!("unmodeled operation {inst:?} in {ir}"),
        }
    }
    panic!("missing return in {ir}");
}

#[test]
fn every_fixed_integer_repartition_preserves_bit_positions() {
    let mut count = 0;
    for width in 1usize..=1024 {
        let mut shapes = Vec::new();
        if width <= 64 {
            shapes.push((1, true));
        }
        for n in 1..=16 {
            if width.is_multiple_of(n) && matches!(width / n, 1 | 8 | 16 | 32 | 64) {
                shapes.push((n, false));
            }
        }
        for &(src, s) in &shapes {
            for &(dst, d) in &shapes {
                if !s || !d {
                    for lane in 0..dst {
                        check(src, dst, width, lane, s, d);
                        count += 1;
                    }
                }
            }
        }
    }
    assert_eq!(count, 1392);
}
