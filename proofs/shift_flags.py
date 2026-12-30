"""Check the poison lowering's temporary chain against guarded_count."""
from pathlib import Path
import re
import subprocess
import sys


def extract(source):
    code = "".join(source.split())
    for part in [
        'Bin(d, op, _, _, Reg(_)) if matches!(op.as_str(), "shl" | "lshr" | "ashr") => {queue.push(*d)}',
        'let flag = |v: Val| match v { Poison => Imm(1), Reg(i) => flags[i], Imm(_) => Imm(0), };',
    ]:
        if code.count("".join(part.split())) != 1:
            raise ValueError(f"review shift flag discovery: {part}")
    template = """
    if let Bin(d, op, w, _, Imm(n)) = inst
        && matches!(op.as_str(), "shl" | "lshr" | "ashr")
        && *n @REL u64::from(*w)
    {
        *inst = Select(*d, Imm(1), Poison, Imm(0));
    }
    """
    dynamic = """
    Bin(d, op, w, a, b)
        if matches!(op.as_str(), "shl" | "lshr" | "ashr") && matches!(*b, Reg(_)) =>
    {
        let Reg(shadow) = flags[*d] else {
            return Err("missing shift validity flag".into());
        };
        let inherited = [flag(*@LEFT), flag(*@RIGHT)];
        let mut validity = Vec::new();
        for incoming in inherited.into_iter().filter(|v| *v != Imm(0)) {
            validity.push((regs, incoming));
            regs += 1;
        }
        let mut invalid = validity.first().map_or(shadow, |v| v.0);
        body.push(Cmp(invalid, "@CMP".into(), *w, *b, Imm(u64::from(*w))));
        for (i, (_, incoming)) in validity.iter().enumerate() {
            let next = validity.get(i + 1).map_or(shadow, |v| v.0);
            body.push(Bin(next, "@OP".into(), 1, Reg(invalid), *incoming));
            invalid = next;
        }
        body.push(Select(regs, Reg(shadow), Imm(@SAFE), *b));
        *b = Reg(regs);
        regs += 1;
    }
    """
    def parse(text):
        pattern = re.escape("".join(text.split()))
        pattern = re.sub(r"@[A-Z]+", "([a-z0-9<>=]+)", pattern)
        row, = re.findall(pattern, code)
        return row

    return parse(template), *parse(dynamic)


def query(w, row):
    relation, left, right, cmp, op, fallback = row
    constant = {">=": "bvuge", ">": "bvugt"}[relation]
    test = {"uge": "bvuge", "ugt": "bvugt", "sge": "bvsge"}[cmp]
    combine = {"or": "or", "and": "and", "xor": "xor"}[op]
    width = f"(_ bv{w} {w})"
    errors = [f"(distinct ({constant} k {width}) oversized)"]
    # Nonexistent shadows lower to Imm(0). Present ones are registers
    # whose values may still be false. Exercise all four layouts.
    for a in ("false", "pa"):
        for b in ("false", "pb"):
            flags = {"a": a, "b": b}
            incoming = [flags[v] for v in (left, right) if flags[v] != "false"]
            # Each allocated temporary is defined once, and the last
            # instruction of the chain writes the designated shadow.
            slots = [*range(len(incoming)), "shadow"]
            regs = {slots[0]: f"({test} k {width})"}
            for i, flag in enumerate(incoming):
                regs[slots[i+1]] = f"({combine} {regs[slots[i]]} {flag})"
            bad = regs["shadow"]
            safe = f"(ite {bad} (_ bv{int(fallback) % (1 << w)} {w}) k)"
            expected = f"(or {a} {b} oversized)"
            errors.extend([f"(distinct {bad} {expected})",
                           f"(distinct {safe} (ite {expected} (_ bv0 {w}) k))",
                           f"(bvuge {safe} {width})"])
    return f"""(set-logic QF_BV)
(declare-const k (_ BitVec {w}))
(declare-const pa Bool)
(declare-const pb Bool)
(define-fun oversized () Bool (not (bvult k {width})))
(assert (or {' '.join(errors)}))
(check-sat)
(reset)
"""


if __name__ == "__main__":
    src = Path("src/poison.rs").read_text()
    row = extract(src)
    tests = [query(w, row) for w in range(1, 65)]
    for old, new in [
        ("*n >= u64", "*n > u64"),
        ('Cmp(invalid, "uge"', 'Cmp(invalid, "ugt"'),
        ('Cmp(invalid, "uge"', 'Cmp(invalid, "sge"'),
        ("[flag(*a), flag(*b)]", "[flag(*a), flag(*a)]"),
        ("[flag(*a), flag(*b)]", "[flag(*b), flag(*b)]"),
        ('Bin(next, "or"', 'Bin(next, "and"'),
        ('Bin(next, "or"', 'Bin(next, "xor"'),
        ("Reg(shadow), Imm(0), *b", "Reg(shadow), Imm(1), *b"),
    ]:
        tests.append(query(8, extract(src.replace(old, new))))
    answers = subprocess.check_output([sys.argv[1], "-in"], text=True, input="".join(tests), timeout=90)
    if answers.split() != ["unsat"]*64 + ["sat"]*8:
        raise ValueError(f"review shift poison results: {answers}")
    print("Shift poison: 64 widths, four flag layouts and eight controls passed")
