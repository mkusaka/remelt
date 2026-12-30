"""Check actual single-operation emissions and prove their bit-vector templates.

The LLVM column uses native-width operations. The Rust column uses u64
operations, explicit masking and arithmetic shifts for signed conversion.
Reject any emission outside the exact templates used by these rules.
"""

import argparse
from dataclasses import dataclass
from pathlib import Path
import subprocess
import tempfile


def bv(n, w=64):
    return f"(_ bv{n} {w})"


def lo(x, w):
    return f"((_ extract {w-1} 0) {x})"


def extend(x, n, signed=False):
    return f"((_ {'sign' if signed else 'zero'}_extend {n}) {x})"


def masked(x, w):
    return f"(bvand {x} {bv((1 << w) - 1)})"


def signed(x, w):
    n = bv(64 - w)
    return f"(bvashr (bvshl {x} {n}) {n})"


def bit(test):
    return f"(ite {test} {bv(1)} {bv(0)})"


@dataclass(frozen=True)
class Rule:
    name: str
    widths: tuple
    output: int
    instruction: str
    expression: str
    llvm: str
    rust: str
    declaration: str = ""

    def ir(self):
        args = ", ".join(f"i{w} %x{i}" for i, w in enumerate(self.widths))
        return (self.declaration + f"define i{self.output} @{self.name}({args}) {{\n"
                f"  %v = {self.instruction}\n  ret i{self.output} %v\n}}\n")

    def entry(self, index):
        n = len(self.widths)
        args = "".join(f"r[{i}] = args[{i}] & mask({w});\n"
                       for i, w in enumerate(self.widths))
        return (f'pub const NAME_{index}: &str = "{self.name}";\n'
                f"#[inline] pub fn entry_{index}(args:&[u64;{n}], fuel:u64)->Result<u64,&'static str>{{\n"
                'if fuel < 2 { return Err("out of fuel"); }\n'
                f'let mut r = [0u64; {n+1}];\n{args}r[{n}] = {self.expression};\n'
                f'return Ok(r[{n}] & mask({self.output}));\n}}\n')

    def mismatch(self):
        # For budgets below 2 the checked header returns before any operation.
        expected = extend(self.llvm, 64 - self.output)
        return f"(distinct {expected} {masked(self.rust, self.output)})"


def saturated(w):
    # Compare the native result (carry/borrow at width w) to the emitted
    # expression, which first saturates at 64 bits, then clamps to mask(w).
    a, b = lo("x", w), lo("y", w)
    p, q = masked("x", w), masked("y", w)
    maximum = bv((1 << w) - 1, w)
    limit = extend(maximum, 64 - w)
    plus = f"(bvadd {a} {b})"
    wide = f"(bvadd {extend(p, 1)} {extend(q, 1)})"
    full = bv((1 << 64) - 1)
    sat = f"(ite (bvugt {wide} {extend(full, 1)}) {full} {lo(wide, 64)})"
    for op, spec, rust in (
        ("uadd.sat", f"(ite (bvult {plus} {a}) {maximum} {plus})",
         f"(ite (bvult {sat} {limit}) {sat} {limit})"),
        ("usub.sat", f"(ite (bvult {a} {b}) {bv(0, w)} (bvsub {a} {b}))",
         f"(ite (bvule {p} {q}) {bv(0)} (bvsub {p} {q}))"),
    ):
        target = f"@llvm.{op}.i{w}"
        method = "saturating_add" if op == "uadd.sat" else "saturating_sub"
        expression = f"(r[0] & mask({w})).{method}(r[1] & mask({w}))"
        if op == "uadd.sat":
            expression += f".min(mask({w}))"
        yield Rule(f"{op.replace('.', '_')}_{w}", (w, w), w,
                   f"call i{w} {target}(i{w} %x0, i{w} %x1)",
                   expression, spec, rust,
                   f"declare i{w} {target}(i{w}, i{w})\n")


def check_saturation_helper(source):
    header = """pub(crate) fn bin(op: &str, w: u32, a: u64, b: u64) -> Trap<u64> {
    let m = mask(w);
    let (a, b) = (a & m, b & m);
    let v = match op {
"""
    if source.count(header) != 1:
        raise ValueError("unexpected binary helper")
    body, end, _ = source.split(header, 1)[1].partition("\n}")
    arms = [line.strip() for line in body.splitlines() if ".sat\"" in line]
    if not end or not body.endswith("    };\n    Ok(v & m)") or arms != [
        '"usub.sat" => a.saturating_sub(b),',
        '"uadd.sat" => a.saturating_add(b).min(m),',
    ]:
        raise ValueError("unrecognized unsigned saturation implementation")


def rules(w):
    a, b = lo("x", w), lo("y", w)
    p, q = masked("x", w), masked("y", w)
    yield from saturated(w)
    for op, symbol in (("add", None), ("sub", None), ("mul", None),
                       ("and", "&"), ("or", "|"), ("xor", "^")):
        expr = f"(r[0] {symbol} r[1])" if symbol else f"r[0].wrapping_{op}(r[1])"
        yield Rule(f"{op}_{w}", (w, w), w, f"{op} i{w} %x0, %x1",
                   f"{expr} & mask({w})", f"(bv{op} {a} {b})",
                   masked(f"(bv{op} {p} {q})", w))
    for op, relation in (("smin", "bvsle"), ("smax", "bvsge"),
                         ("umin", "bvule"), ("umax", "bvuge")):
        method = op[1:]
        pred = "bv" + op[0] + ("lt" if method == "min" else "gt")
        if op.startswith("s"):
            left, right = signed(p, w), signed(q, w)
            expr = (f"(signed(r[0], {w}).{method}(signed(r[1], {w})) as u64)"
                    f" & mask({w})")
        else:
            left, right = masked(p, w), masked(q, w)
            expr = f"(r[0] & mask({w})).{method}(r[1] & mask({w}))"
        target = f"@llvm.{op}.i{w}"
        yield Rule(f"{op}_{w}", (w, w), w,
                   f"call i{w} {target}(i{w} %x0, i{w} %x1)", expr,
                   f"(ite ({relation} {a} {b}) {a} {b})",
                   masked(f"(ite ({pred} {left} {right}) {left} {right})", w),
                   f"declare i{w} {target}(i{w}, i{w})\n")
    for op, symbol in (("eq", "=="), ("ne", "!="), ("ult", "<"), ("ule", "<="),
                       ("ugt", ">"), ("uge", ">="), ("slt", "<"), ("sle", "<="),
                       ("sgt", ">"), ("sge", ">=")):
        pred = {"eq": "=", "ne": "distinct"}.get(op, "bv" + op)
        if op.startswith("s"):
            lhs, rhs = [f"signed(r[{i}], {w})" for i in range(2)]
            left, right = signed(p, w), signed(q, w)
        else:
            lhs, rhs = [f"(r[{i}] & mask({w}))" for i in range(2)]
            left, right = masked(p, w), masked(q, w)
        yield Rule(f"cmp_{op}_{w}", (w, w), 1, f"icmp {op} i{w} %x0, %x1",
                   f"u64::from({lhs} {symbol} {rhs})",
                   f"(ite ({pred} {a} {b}) #b1 #b0)", bit(f"({pred} {left} {right})"))
    yield Rule(f"pick_{w}", (1,w,w), w, f"select i1 %x0, i{w} %x1, i{w} %x2",
               "if r[0] != 0 { r[1] } else { r[2] }",
               f"(ite (= {lo('x',1)} #b1) {b} {lo('z',w)})",
               f"(ite (distinct {masked('x',1)} {bv(0)}) {q} {masked('z',w)})")
    for out in range(1, 65):
        if w == out:
            continue
        for op in (("zext","sext") if w < out else ("trunc",)):
            dest = min(w,out)
            expr = (f"(signed(r[0], {w}) as u64) & mask({out})" if op == "sext"
                    else f"r[0] & mask({dest})")
            spec = lo(a,out) if out < w else extend(a,out-w,op == "sext")
            actual = masked(signed(p,w),out) if op == "sext" else masked(p,dest)
            yield Rule(f"{op}_{w}_{out}", (w,), out, f"{op} i{w} %x0 to i{out}",
                       expr, spec, actual)
    for k in range(w):
        count = bv(k)
        for op, expr, actual in (
            ("shl", f"(r[0] << {k}) & mask({w})", masked(f"(bvshl {p} {count})",w)),
            ("lshr", f"(r[0] & mask({w})) >> {k}", f"(bvlshr {masked(p,w)} {count})"),
            ("ashr", f"((signed(r[0], {w}) >> {k}) as u64) & mask({w})",
             masked(f"(bvashr {signed(p,w)} {count})",w)),
        ):
            yield Rule(f"{op}_{w}_{k}", (w,), w, f"{op} i{w} %x0, {k}",
                       expr, f"(bv{op} {a} {bv(k,w)})", actual)


def validate_output(group, source):
    for i, rule in enumerate(group):
        if source.count(rule.entry(i)) != 1:
            raise ValueError(f"unrecognized entry for {rule.name}")
        route = (f'"{rule.name}" => entry_{i}(args.try_into().map_err(|_| "argument count")?,'
                 'fuel).map_err(String::from),')
        if source.count(route) != 1:
            raise ValueError(f"wrong name routing for {rule.name}")


def prove(z3, groups):
    text = "(set-logic QF_BV)\n(set-option :timeout 30000)\n"
    text += "".join(f"(declare-const {v} (_ BitVec 64))\n" for v in "xyz")
    for group in groups:
        terms = "\n".join(r.mismatch() for r in group)
        text += f"(push)\n(assert (or {terms}))\n(check-sat)\n(pop)\n"
    proc = subprocess.run([z3,"-in"], input=text, text=True, capture_output=True,
                          check=True, timeout=300)
    answers = proc.stdout.splitlines()
    if len(answers) != len(groups):
        raise ValueError("missing or extra solver result")
    for result, group in zip(answers, groups):
        if result != "unsat":
            raise ValueError(f"{group[0].name} through {group[-1].name}: {result}")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("remelt", type=Path)
    cli.add_argument("z3", type=Path)
    args = cli.parse_args()
    check_saturation_helper(Path("src/runtime.rs").read_text())
    groups = []
    with tempfile.TemporaryDirectory() as tmp:
        file = Path(tmp) / "rules.ll"
        for width in range(1,65):
            rows = list(rules(width))
            for index in range(0,len(rows),96):
                group = rows[index:index+96]
                file.write_text("".join(rule.ir() for rule in group))
                subprocess.run(["llvm-as", file, "-o", "/dev/null"], check=True, timeout=30)
                for mode in ([],["--opt"]):
                    output = subprocess.check_output([args.remelt,"emit",file,*mode],
                                                     text=True, timeout=30)
                    validate_output(group,output)
                groups.append(group)
    total = sum(map(len,groups))
    if total != 13760:
        raise ValueError(f"incomplete inventory: {total}")
    prove(args.z3, groups)
    print(f"Verified {total} scalar templates, {2*total} emitted entries, {len(groups)} unsat groups")


if __name__ == "__main__":
    main()
