"""Check emitted widening products for independent scalar and four-lane inputs."""
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def probe(n, part, lane):
    name = f"{part}{n}_{lane}"
    args = ", ".join(f"i64 %{a}{i}" for a in "ab" for i in range(n))
    lines = [f"define i64 @{name}({args}) {{"]
    ty = "i64" if n == 1 else "<4 x i64>"
    wide = "i128" if n == 1 else "<4 x i128>"
    for a in "ab":
        operand = f"%{a}0"
        if n != 1:
            operand = "zeroinitializer"
            for i in range(n):
                lines.append(f"%v{a}{i} = insertelement {ty} {operand}, i64 %{a}{i}, i32 {i}")
                operand = f"%v{a}{i}"
        lines.append(f"%{a} = zext {ty} {operand} to {wide}")
    lines.append(f"%low = mul nuw {wide} %a, %b")
    if part != "low":
        shift = "64" if n == 1 else "<i128 64, i128 64, i128 64, i128 64>"
        lines.append(f"%high = lshr {wide} %low, {shift}")
    if part == "mix":
        lines.append(f"%mix = xor {wide} %high, %low")
    lines.append(f"%t = trunc {wide} %{part} to {ty}")
    if n != 1:
        lines.append(f"%out = extractelement {ty} %t, i32 {lane}")
    lines.append("ret i64 %t" if n == 1 else "ret i64 %out")
    return name, "\n".join(lines) + "\n}\n"


def runtime_shift(source):
    # These helpers all run with 64-bit words in the probes.
    mask, = re.findall(r"pub\(crate\) fn mask\(w: u32\) -> u64 \{\n(.*?)\n}", source)
    if mask.strip() != "u64::MAX.checked_shr(64u32.saturating_sub(w)).unwrap_or(0)":
        raise ValueError("review 64-bit mask")
    cast, = re.findall(r"pub\(crate\) fn cast\(.*?\n(.*?)\n}", source, re.S)
    if not cast.strip().startswith('let v = match op {\n        "bitcast" if w == out '
                                   '&& (1..=64).contains(&w) => a,') or not cast.endswith(
                                       '    };\n    Ok(v & mask(out))'):
        raise ValueError("review 64-bit bitcast")
    body, = re.findall(r"pub\(crate\) fn bin\(.*?\n(.*?)\n}", source, re.S)
    if not body.strip().startswith("let m = mask(w);\n    let (a, b) = (a & m, b & m);\n"
                                   "    let v = match op {") or not body.endswith("    };\n    Ok(v & m)"):
        raise ValueError("review binary helper")
    arm, = [line.strip() for line in body.splitlines() if "mulhi" in line]
    m = re.fullmatch(r'"mulhi" if w == 64 => \(\(u128::from\(a\) \* u128::from\(b\)\) >> (\d+)\) as u64,', arm)
    if not m or int(m[1]) >= 128:
        raise ValueError("review high product")
    return int(m[1])


def product(x, y):
    return f"(bvmul ((_ zero_extend 64) {x}) ((_ zero_extend 64) {y}))"


def execute(source, index, name, count, shift):
    prefix = (f'pub const NAME_{index}: &str = "{name}";\n'
              f"#[inline] pub fn entry_{index}(args:&[u64;{count}], fuel:u64)->Result<u64,&'static str>{{\n")
    route = f'"{name}" => entry_{index}(args.try_into().map_err(|_| "argument count")?,fuel).map_err(String::from),'
    if source.count(route) != 1:
        raise ValueError(f"invalid dispatch for {name}")
    _, tail = source.split(prefix)
    body, _ = tail.split("\n}", 1)
    charge, storage, *lines, ret = body.splitlines()
    if not re.fullmatch(r'if fuel < \d+ \{ return Err\("out of fuel"\); }', charge):
        raise ValueError(charge)
    size, = re.fullmatch(r"let mut r = \[0u64; (\d+)\];", storage).groups()
    regs = {}

    def read(operand):
        if operand == "0u64":
            return "(_ bv0 64)"
        return regs[operand]

    reg = r"(r\[\d+\])"
    for line in lines:
        dst, expr = re.fullmatch(r"(r\[\d+\]) = (.*);", line).groups()
        if dst in regs or int(dst[2:-1]) >= int(size):
            raise ValueError(f"invalid register {dst}")
        if m := re.fullmatch(r"args\[(\d+)\] & mask\(64\)", expr):
            if int(m[1]) >= count:
                raise ValueError(expr)
            value = f"x{m[1]}"
        elif m := re.fullmatch(reg + r"\.wrapping_mul\(" + reg + r"\) & mask\(64\)", expr):
            value = f"(bvmul {read(m[1])} {read(m[2])})"
        elif m := re.fullmatch(r'bin\("mulhi", 64, ' + reg + ", " + reg + r"\)\?", expr):
            p = product(read(m[1]), read(m[2]))
            value = f"((_ extract 63 0) (bvlshr {p} (_ bv{shift} 128)))"
        elif m := re.fullmatch(r"\((0u64|r\[\d+\]) \^ " + reg + r"\) & mask\(64\)", expr):
            value = f"(bvxor {read(m[1])} {read(m[2])})"
        elif m := re.fullmatch(r'cast\("bitcast", 64, ' + reg + r", 64\)\?", expr):
            value = read(m[1])
        elif m := re.fullmatch(r"if 1u64 != 0 \{ " + reg + r" } else \{ \1 }", expr):
            value = read(m[1])
        else:
            raise ValueError(f"unmodeled emitted instruction: {line}")
        regs[dst] = value
    return read(re.fullmatch(r"return Ok\(" + reg + r" & mask\(64\)\);", ret)[1])


CASES = [(n, part, lane) for n in (1, 4) for part in ("low", "high", "mix") for lane in range(n)]


def mismatch(source):
    shift = runtime_shift(source)
    words = {}
    for i, (n, part, lane) in enumerate(CASES):
        name, _ = probe(n, part, lane)
        words[n, part, lane] = execute(source, i, name, 2*n, shift)
    checks = []
    for n in (1, 4):
        for lane in range(n):
            low, high, mix = (words[n, part, lane] for part in ("low", "high", "mix"))
            p = product(f"x{lane}", f"x{lane+n}")
            folded = f"((_ extract 63 0) (bvxor {p} (bvlshr {p} (_ bv64 128))))"
            checks += [f"(distinct (concat {high} {low}) {p})", f"(distinct {mix} {folded})"]
    return "(or " + " ".join(checks) + ")"


def solve(solver, script, expected):
    result = subprocess.check_output([solver, "-in", "-T:30"], input=script + "\n(check-sat)\n",
                                     text=True, timeout=40).strip()
    if result != expected:
        raise ValueError(f"wide multiplication: expected {expected}, got {result}")


def verify(compiler, solver):
    # Establish nuw and Rust u128 multiplication's precondition over integers.
    solve(solver, f"""(set-logic QF_NIA)
(declare-const x Int) (declare-const y Int)
(assert (and (<= 0 x) (< x {1 << 64}) (<= 0 y) (< y {1 << 64})))
(assert (or (< (* x y) 0) (>= (* x y) {1 << 128})))""", "unsat")
    prefix = "(set-logic QF_BV)\n" + "".join(
        f"(declare-const x{i} (_ BitVec 64))\n" for i in range(8))
    # Use a fixed distinguishing witness only for the expected-sat mutations.
    witness = "".join(f"(assert (= x{i} (_ bv{word} 64)))\n"
                      for i, word in enumerate([(1 << 64)-1, 2, 3, 4, 2, 3, 6, 7]))
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "wide.ll"
        path.write_text("".join(probe(*case)[1] for case in CASES))
        subprocess.run(["llvm-as", path, "-o", path.with_suffix(".bc")], check=True)
        for flags in ([], ["--opt"]):
            source = subprocess.check_output([compiler, "emit", path, *flags], text=True)
            solve(solver, prefix + f"(assert {mismatch(source)})", "unsat")
            # Alter the actual emitted text. The solver must exhibit a difference
            # for each changed product, lane assignment and XOR, in both modes.
            for original, bad in [
                ("u128::from(b)) >> 64", "u128::from(b)) >> 63"),
                ("r[0].wrapping_mul(r[4])", "r[0].wrapping_mul(r[5])"),
                ("r[9] ^ r[8]", "r[9] ^ r[9]"),
            ]:
                if original not in source:
                    raise ValueError(f"missing control: {original}")
                changed = source.replace(original, bad, 1)
                solve(solver, prefix + witness + f"(assert {mismatch(changed)})", "sat")
            print(flags, "15 emitted widening-product entries and three negative controls passed")


if __name__ == "__main__":
    verify(*sys.argv[1:])
