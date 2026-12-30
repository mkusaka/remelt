"""Compare the checked-in LLVM opcode examples against Clang and emitted Rust."""

import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TABLE = ROOT / "docs/coverage.md"
CONTRACT = ROOT / "tests/contract.rs"
# LLVM 19.1.7 rows, normalized to LF. Review IDs, status and family before updating.
ROW_SHA256 = "68bc01d3be2ad8261ddc568ad5ebd63ca37231ad09d8ea0cc5685d5722e9d987"


def inventory(markdown):
    lines = [s for s in markdown.splitlines() if re.match(r"^\|\s*\d", s)]
    digest = hashlib.sha256(("\n".join(lines) + "\n").encode()).hexdigest()
    if digest != ROW_SHA256:
        raise ValueError("opcode inventory changed, review rows against the pinned LLVM definitions")
    return dict(re.findall(r"`(\w+)` \| (subset|reject) \|", "\n".join(lines)))


def fixtures(source, rows):
    # Deliberately limited to the literal match arms used by tests/contract.rs.
    # Consume each entire arm so unsupported syntax cannot silently skip a case.
    cases = {}
    seen = set()
    string = r'"(?:[^"\\]|\\.)*"'
    names = r'("[a-z0-9_]+"(?:\s*\|\s*"[a-z0-9_]+")*)'
    for function, status in [("accepted", "subset")]:
        section = re.search(rf"^fn {function}\(.*?match op \{{(.*?)_ => panic!", source, re.M | re.S)
        if not section:
            raise ValueError(f"missing {function} fixture table")
        text = section[1].strip()
        value = rf"\(\s*({string})\s*,\s*(\d+)\s*,?\s*\)" if status == "subset" else rf"({string})"
        while text:
            arm = re.match(rf"{names}\s*=>\s*{value}\s*,", text)
            if not arm:
                raise ValueError(f"unsupported {function} fixture syntax")
            text = text[arm.end():].lstrip()
            body = json.loads(arm[2])
            for name in re.findall(r'"(\w+)"', arm[1]):
                if name in seen or rows.get(name) != status:
                    raise ValueError(f"duplicate, unknown or misclassified fixture {name}")
                seen.add(name)
                if not re.search(rf"^(?:%[\w.]+ = )?{name}\b", body, re.M):
                    raise ValueError(f"fixture does not exercise {name}")
                if status == "subset":
                    expected = int(arm[3])
                    if not 0 <= expected <= 255:
                        raise ValueError(f"expected result outside i8 for {name}")
                    cases[name] = (body, expected)
    if seen != rows.keys():
        raise ValueError(f"missing fixtures for {sorted(rows.keys() - seen)}")
    return cases


def compare(label, output, cases):
    expected = [f"{name} {value}" for name, (_, value) in cases.items()]
    actual = output.splitlines()
    if len(actual) != len(expected):
        raise ValueError(f"{label} returned {len(actual)} rows, expected {len(expected)}")
    for got, want in zip(actual, expected):
        if got != want:
            raise ValueError(f"{label} mismatch, expected {want}, got {got}")
    print(f"{label} matched {len(expected)} opcode rows")


def exercise(work, cases, remelt):
    def run(*args, capture=False):
        return subprocess.run(args, cwd=work, check=True, timeout=180, text=True,
                              stdout=subprocess.PIPE if capture else None).stdout

    funclets = ("catchswitch", "catchpad", "catchret", "cleanuppad", "cleanupret")
    windows = {name: cases[name] for name in funclets}
    cases = {name: probe for name, probe in cases.items() if name not in funclets}
    if len({windows[name] for name in funclets[:3]}) != 1 or windows["cleanupret"] != windows["cleanuppad"]:
        raise ValueError("the shared funclet fixtures must match")
    module = (ROOT / "tests/funclets.ll").read_text()
    module = module.replace("; INSERT_RTTI", (ROOT / "src/msvc-int.ll").read_text())
    module = module.replace("; INSERT_CATCH", windows["catchret"][0])
    module = module.replace("; INSERT_CLEANUP", windows["cleanupret"][0])
    (work / "windows.ll").write_text(module)
    run(os.getenv("LLVM_AS", "llvm-as"), "windows.ll", "-o", "windows.bc")
    # Cross-compile the original IR on Linux. The Windows portability job
    # links and runs the native executable from this same fixture.
    run(os.getenv("CLANG", "clang"), "--target=x86_64-pc-windows-msvc",
        "-O2", "-c", "windows.bc", "-o", "windows.obj")
    for mode, flags in [("win_default", []), ("win_optimized", ["--opt"])]:
        source = work / f"{mode}.rs"
        run(remelt, "emit", "windows.ll", *flags, "-o", source.name)
        with source.open("a") as out:
            out.write("\nfn main() {\n")
            for name in windows:
                out.write(f'println!("{name} {{}}", run("probe_{name}", &[], 500).unwrap());\n')
            out.write("}\n")
        run("rustc", "--edition=2024", "-Dwarnings", "-C", "link-arg=-fuse-ld=mold",
            source.name, "-o", mode)
        compare(mode, run(f"./{mode}", capture=True), windows)

    ir = ['target datalayout = "e-p:64:64-i64:64"', 'target triple = "x86_64-pc-linux-gnu"',
           "define i8 @helper() {\nret i8 11\n}"]
    native = ["#include <stdio.h>", "int main(void) {"]
    generated = ["fn main() {"]
    for name, (body, _) in cases.items():
        symbol = "probe_" + name
        if name in ("landingpad", "resume"):
            if cases["landingpad"] != cases["resume"]:
                raise ValueError("the shared unwind fixture must match")
            if name == "landingpad":
                wrapper = (ROOT / "tests/throws.ll").read_text()
                ir.append(wrapper.replace("; INSERT_BODY", body))
        elif name == "invoke":
            wrapper = (ROOT / "tests/invoke.ll").read_text()
            ir.append(wrapper.replace("; INSERT_BODY", body))
        elif name == "va_arg":
            wrapper = (ROOT / "tests/variadic.ll").read_text()
            ir.append(wrapper.replace("; INSERT_BODY", body))
        else:
            ir.append(f"define i8 @{symbol}() {{\nentry:\n{body}\n}}")
        native.append(f'extern unsigned char {symbol}(void); printf("{name} %u\\n", (unsigned){symbol}());')
        generated.append(f'println!("{name} {{}}", run("{symbol}", &[], 500).unwrap());')
    (work / "cases.ll").write_text("\n".join(ir) + "\n")
    (work / "native.c").write_text("\n".join(native + ["return 0;", "}"]))
    run(os.getenv("LLVM_AS", "llvm-as"), "cases.ll", "-o", "cases.bc")
    run(os.getenv("CLANG", "clang"), "-O2", "-fuse-ld=mold", "cases.bc", "native.c", "-lm", "-lstdc++", "-o", "native")
    compare("native", run("./native", capture=True), cases)
    for mode, flags in [("default", []), ("optimized", ["--opt"])]:
        source = work / f"{mode}.rs"
        run(remelt, "emit", "cases.ll", *flags, "-o", source.name)
        with source.open("a") as out:
            out.write("\n" + "\n".join(generated + ["}"]))
        run("rustc", "--edition=2024", "-Dwarnings", "-C", "link-arg=-fuse-ld=mold",
            source.name, "-o", mode)
        compare(mode, run(f"./{mode}", capture=True), cases)


def main():
    cases = fixtures(CONTRACT.read_text(), inventory(TABLE.read_text()))
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        subprocess.run(["cargo", "build", "--offline", "--locked", "--bin", "remelt",
                        "--target-dir", work / "target"], cwd=ROOT, check=True,
                       env=dict(os.environ, RUSTFLAGS="-C link-arg=-fuse-ld=mold"))
        exercise(work, cases, work / "target/debug/remelt")


if __name__ == "__main__":
    main()
