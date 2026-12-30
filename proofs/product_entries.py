"""Check actual multiply-high scalar and vector routes to the verified bin arms."""
from pathlib import Path
import subprocess
import sys
import tempfile


def fixture(op, w, n, i):
    ty = f"i{w}"
    args = ", ".join(f"{ty} %a{j}" for j in range(2 * max(n, 1)))
    lines = [f"define {ty} @{op}_{w}_{n}_{i}({args}) {{"]
    if n:
        shape = f"<{n} x {ty}>"
        for side in range(2):
            prev = "zeroinitializer"
            for lane in range(n):
                j = side * n + lane
                lines.append(f"%v{j} = insertelement {shape} {prev}, {ty} %a{j}, i32 {lane}")
                prev = f"%v{j}"
        lines.append(f"%p = call {shape} @llvm.{op}.v{n}{ty}({shape} %v{n-1}, {shape} %v{2*n-1})")
        lines.append(f"%r = extractelement {shape} %p, i32 {i}")
    else:
        lines.append(f"%r = call {ty} @llvm.{op}.{ty}({ty} %a0, {ty} %a1)")
    return "\n".join([*lines, f"ret {ty} %r", "}", ""])


def expected(index, op, w, n, i):
    count = max(n, 1)
    first = 4*n + 2
    result = first-1 if n else first
    lines = [
        f'pub const NAME_{index}: &str = "{op}_{w}_{n}_{i}";',
        f"#[inline] pub fn entry_{index}(args:&[u64;{2*count}], fuel:u64)->Result<u64,&'static str>{{",
        f'if fuel < {3*n+2} {{ return Err("out of fuel"); }}',
        f'let mut r = [0u64; {first+count}];',
    ]
    for j in range(2*count):
        lines.append(f'r[{j}] = args[{j}] & mask({w});')
    for j in range(count):
        lines.append(f'r[{first+j}] = bin("{op}", {w}, r[{j}], r[{j+count}])?;')
    if n:
        lines.append(f'r[{result}] = cast("bitcast", {w}, r[{first+i}], {w})?;')
    lines.extend([f'return Ok(r[{result}] & mask({w}));', '}', ''])
    return "\n".join(lines)


def check(source, group):
    if source.count("pub fn entry_") != len(group):
        raise ValueError("review product entry set")
    for index, case in enumerate(group):
        if expected(index, *case) not in source:
            raise ValueError(f"review product entry {index}: {case}")


def verify(compiler):
    runtime = Path("src/runtime.rs").read_text()
    helpers = []
    for name in ("mask", "signed", "bin", "cast"):
        head = f"pub(crate) fn {name}("
        helpers.append(head + runtime.split(head)[1].split("\n}")[0] + "\n}")
    if ('let v = match op {\n        "bitcast" if w == out && (1..=64).contains(&w) => a,'
            not in helpers[-1] or not helpers[-1].endswith("};\n    Ok(v & mask(out))\n}")):
        raise ValueError("review same-width bitcast")
    cases = []
    for op in ("smulh", "umulh"):
        cases.extend((op, w, 0, 0) for w in range(1, 65))
        cases.extend((op, w, n, i) for w in (1, 8, 16, 32, 64)
                     for n in range(1, 17) for i in range(n))
    if len(cases) != 1488:
        raise ValueError("incomplete product entry corpus")
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "products.ll"
        for start in range(0, len(cases), 80):
            group = cases[start:start+80]
            path.write_text("".join(fixture(*case) for case in group))
            for mode in ([], ["--opt"]):
                source = subprocess.check_output([compiler, "emit", path, *mode], text=True)
                if any(source.count(helper) != 1 for helper in helpers):
                    raise ValueError("review emitted product helpers")
                check(source, group)
                if start == 0:
                    for old, new in [
                        ('bin("smulh", 64,', 'bin("umulh", 64,'),
                        ('bin("smulh", 63,', 'bin("smulh", 62,'),
                        ('bin("smulh", 1, r[1], r[3])', 'bin("smulh", 1, r[1], r[2])'),
                        ('cast("bitcast", 1, r[11]', 'cast("bitcast", 1, r[10]'),
                        ('fuel < 8', 'fuel < 7'),
                    ]:
                        try:
                            check(source.replace(old, new, 1), group)
                        except ValueError:
                            continue
                        raise ValueError(f"missed product mutation: {old}")
    print("2976 multiply-high entries and 10 emission controls passed")


if __name__ == "__main__":
    verify(sys.argv[1])
