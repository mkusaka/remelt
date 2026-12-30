"""Compare emitted dynamic pointer insertion, null tests and packed masks to LLVM."""
from pathlib import Path
import re
import subprocess
import sys
import tempfile


PROBE = """define i8 @probe(ptr %p, i64 %index) {
    %v = insertelement <4 x ptr> zeroinitializer, ptr %p, i64 %index
    %mask = icmp PRED <4 x ptr> %v, zeroinitializer
    %bits = bitcast <4 x i1> %mask to i4
    %result = zext i4 %bits to i8
    ret i8 %result
}
"""


def word(n):
    if not 0 <= n < 2**64:
        raise ValueError(n)
    return f"(_ bv{n} 64)"


def query(source, pred):
    # The pointer comparison proof independently checks the scalar helper.
    for part in ['"eq" => Ok(u64::from(a == b))', '"ne" => Ok(u64::from(a != b))',
                 'if let Some(predicate) = op.strip_prefix(\'p\')',
                 'u64::MAX.checked_shr(64u32.saturating_sub(w)).unwrap_or(0)',
                 '"bitcast" if w == out && (1..=64).contains(&w) => a,',
                 'Ok(v & mask(out))']:
        if "".join(source.split()).count("".join(part.split())) != 1:
            raise ValueError(f"review pointer mask helper: {part}")
    entry = '''"probe" => {
if args.len() != 2 { return Err("argument count"); }
let mut entry = Frame::new(0, 37, m.mark());
entry.regs[0] = args[0] & mask(64);
entry.regs[1] = args[1] & mask(64);
entry
},'''
    if source.count(entry) != 1:
        raise ValueError("review pointer mask arguments")
    body, = re.findall(r'\(0,0,0\) => \{\nm\.charge\(38\)\?;\n(.*?)\nm\.restore\(fr.mark\);',
                       source, re.S)
    regs = {"r[0]": "p", "r[1]": "index"}
    guards = []

    def read(v):
        if val := re.fullmatch(r"(\d+)u64", v):
            return word(int(val[1]))
        return regs[v]

    def bit(test):
        return f"(ite {test} {word(1)} {word(0)})"

    def expression(text):
        if m := re.fullmatch(r'u64::from\(\((\S+) & mask\(64\)\) (==|<) \((\S+) & mask\(64\)\)\)', text):
            op = "=" if m[2] == "==" else "bvult"
            return bit(f"({op} {read(m[1])} {read(m[3])})")
        if m := re.fullmatch(r'if (\S+) != 0 \{ (\S+) } else \{ (\S+) }', text):
            return f"(ite (distinct {read(m[1])} {word(0)}) {read(m[2])} {read(m[3])})"
        if m := re.fullmatch(r'cmp\("p(eq|ne)",64,([^,]+),([^,]+)\)\?', text):
            op = "=" if m[1] == "eq" else "distinct"
            return bit(f"({op} {read(m[2])} {read(m[3])})")
        if m := re.fullmatch(r'cast\("bitcast", 4, (\S+), 4\)\?', text):
            return f"(bvand {read(m[1])} {word(15)})"
        if m := re.fullmatch(r'(.+) & mask\(([148])\)', text):
            if shift := re.fullmatch(r'\((\S+) << ([0-3])\)', m[1]):
                value = f"(bvshl {read(shift[1])} {word(int(shift[2]))})"
            elif merge := re.fullmatch(r'\((\S+) \| (\S+)\)', m[1]):
                value = f"(bvor {read(merge[1])} {read(merge[2])})"
            else:
                value = read(m[1])
            return f"(bvand {value} {word(2**int(m[2])-1)})"
        raise ValueError(text)

    lines = body.splitlines()
    for line in lines[:-1]:
        if m := re.fullmatch(r'if (r\[\d+\])!=0\{return Err\("poison consumed"\)}', line):
            guards.append(f"(distinct {read(m[1])} {word(0)})")
        elif m := re.fullmatch(r'(r\[(?:[0-9]|[12][0-9]|3[0-6])\]) ?= ?(.+);', line):
            if m[1] in regs:
                raise ValueError(line)
            regs[m[1]] = expression(m[2])
        else:
            raise ValueError(line)
    result = re.fullmatch(r'let result = (.+);', lines[-1])
    if not result or len(guards) != 4:
        raise ValueError("review pointer mask return or guards")
    # If the pointer is null, every lane stays null. Otherwise exactly
    # the selected lane is non-null. The first lane is the low mask bit.
    expected = "nonnull" if pred == "ne" else f"(bvxor nonnull {word(15)})"
    return f"""(set-logic QF_BV)
(declare-const p (_ BitVec 64))
(declare-const index (_ BitVec 64))
(define-fun valid () Bool (bvult index {word(4)}))
(define-fun nonnull () (_ BitVec 64)
    (ite (= p {word(0)}) {word(0)} (bvshl {word(1)} index)))
(assert (or (distinct (or {' '.join(guards)}) (not valid))
            (and valid (distinct {expression(result[1])} {expected}))))
(check-sat)
"""


def verify(compiler, solver):
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "probe.ll"
        for pred, opposite in [("eq", "ne"), ("ne", "eq")]:
            path.write_text(PROBE.replace("PRED", pred))
            for flags in [[], ["--opt"]]:
                source = subprocess.check_output([compiler, "emit", path, *flags], text=True)

                def check(text, expected):
                    answer = subprocess.check_output([solver, "-in"], input=query(text, pred),
                                                     text=True, timeout=30).strip()
                    if answer != expected:
                        raise ValueError(f"pointer mask expected {expected}, got {answer}")

                check(source, "unsat")
                for before, after in [('< (4u64 & mask(64))', '< (3u64 & mask(64))'),
                                      (f'cmp("p{pred}",64,', f'cmp("p{opposite}",64,'),
                                      ('(r[30] << 3)', '(r[30] << 2)'),
                                      ('== (2u64 & mask(64))', '== (1u64 & mask(64))')]:
                    check(source.replace(before, after, 1), "sat")
                print(flags, pred, "packed pointer mask, bounds and four controls verified")


if __name__ == "__main__":
    verify(*sys.argv[1:])
