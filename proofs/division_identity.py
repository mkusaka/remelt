"""Verify exact div/rem LLVM bodies for fixed positive constants."""
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def cases():
    for width in (8, 16, 32, 64):
        for op in ("sdiv", "udiv", "srem", "urem"):
            for divisor in (3, 5, 7):
                yield width, op, divisor


def check(ir, name, width, op, divisor):
    tag = f"; probes::probe_{name}\n"
    if ir.count(tag) != 1:
        raise ValueError(f"missing or duplicated {name}")
    body = ir.split(tag)[1].split("\n}", 1)[0]
    lines = [s.strip() for s in body.splitlines() if not s.startswith(";")]
    if len(lines) != 4 or not lines[1].endswith(":"):
        raise ValueError(f"unexpected instructions for {name}: {lines}")
    header, _, instruction, ret = lines
    signed = op.startswith("s")
    ty = f"i{width}"
    bound = 1 << (width - int(signed))
    if op.endswith("div"):
        low, high = (-(bound // divisor) if signed else 0), (bound-1)//divisor + 1
    else:
        low, high = (1-divisor if signed else 0), divisor
    interval = rf"(?:range\({ty} {low}, {high}\) )?"
    pattern = rf"define (?:noundef )?{interval}{ty} @[^ (]+\({ty} (?:noundef )?%a\) "
    if not re.match(pattern, header):
        raise ValueError(f"unexpected signature or range: {header}")
    result, expr = instruction.split(" = ", 1)
    if expr != f"{op} {ty} %a, {divisor}" or ret != f"ret {ty} {result}":
        raise ValueError(f"wrong operation or return: {lines}")


def controls(ir):
    name = "sdiv_8_3"
    tag = f"; probes::probe_{name}\n"
    body = ir.split(tag, 1)[1].split("\n}", 1)[0]
    original = tag + body + "\n}"
    signature = (name, 8, "sdiv", 3)
    check(original, *signature)
    for wrong in ("udiv i8 %a, 3", "sdiv i8 3, %a", "sdiv i8 %a, 5"):
        altered = original.replace("sdiv i8 %a, 3", wrong)
        try:
            check(altered, *signature)
        except ValueError as error:
            if not str(error).startswith("wrong operation or return"):
                raise
        else:
            raise AssertionError(f"accepted incorrect instruction: {wrong}")


def verify(compiler, flags):
    modules, bridges = [], []
    for i, (width, op, divisor) in enumerate(cases()):
        name = f"{op}_{width}_{divisor}"
        ty = f"i{width}"
        rust = ("i" if op.startswith("s") else "u") + str(width)
        modules.append(f"define {ty} @{name}({ty} %a) {{\n"
                       f" %r = {op} {ty} %a, {divisor}\n ret {ty} %r\n}}\n")
        bridges.append(f"#[inline(never)] pub fn probe_{name}(a: {rust})->{rust} {{\n"
                       f" entry_{i}(&[a as u{width} as u64], 2).unwrap() as {rust}\n}}\n")
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        path = work / "input.ll"
        path.write_text("".join(modules))
        subprocess.run(["llvm-as", path, "-o", "/dev/null"], check=True)
        source = subprocess.check_output([compiler, "emit", path, *flags], text=True)
        rust = work / "probes.rs"
        rust.write_text(source + "".join(bridges))
        out = work / "output.ll"
        subprocess.run(["rustc", "--crate-type=lib", "--edition=2024", "-O",
                        "-Cllvm-args=-inline-threshold=5000", "--emit=llvm-ir",
                        "-o", out, rust], check=True, timeout=120)
        ir = out.read_text()
        for width, op, divisor in cases():
            check(ir, f"{op}_{width}_{divisor}", width, op, divisor)
        if len(modules) != 48:
            raise ValueError("incomplete div/rem inventory")
        controls(ir)
        print(flags, len(modules), "identical div/rem bodies and controls passed")


if __name__ == "__main__":
    for mode in ([], ["--opt"]):
        verify(sys.argv[1], mode)
