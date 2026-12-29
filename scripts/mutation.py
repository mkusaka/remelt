"""Run a small deterministic mutation suite against the runtime property tests."""
import os
from pathlib import Path
import subprocess
import tempfile

root = Path(__file__).resolve().parent.parent
source = (root / "src/runtime.rs").read_text()
mutations = [
    ("a.wrapping_add(b)", "a.wrapping_sub(b)"),
    ("a.wrapping_mul(b)", "a.wrapping_add(b)"),
    ("a.checked_div(b)", "a.checked_rem(b)"),
    ("a & b,", "a | b,"),
    ("a ^ b,", "a | b,"),
    ("b >= u64::from(w.min(64))", "b > u64::from(w.min(64))"),
    ("signed(a, w) >> b", "signed(a, w) << b"),
    ('"ule" => a <= b,', '"ule" => a < b,'),
    ("signed(a, w) >= signed(b, w)", "signed(a, w) > signed(b, w)"),
    ("value.count_ones()", "value.count_zeros()"),
    ("value.reverse_bits()", "value.swap_bytes()"),
    ("\n        Ok(u64::from_le_bytes(buf)", "\n        Ok(u64::from_be_bytes(buf)"),
    ("return Ok(u64::from_le_bytes(buf)", "return Ok(u64::from_be_bytes(buf)"),
    ("self.charge(bytes.len() as u64)?", "self.charge(0)?"),
    ("self.fuel.checked_sub(n)", "self.fuel.checked_add(n)"),
    ("self.next_id += 1;", "self.next_id += 0;"),
    ("self.stack.drain(mark..)", "self.stack.drain(self.stack.len()..)"),
]

with tempfile.TemporaryDirectory() as tmp:
    work = Path(tmp)
    for name in ["properties.rs", "global_tests.rs"]:
        (work / name).write_bytes((root / "src" / name).read_bytes())
    (work / "suite.rs").write_text("#![forbid(unsafe_code)]\nmod runtime; mod properties; mod global_tests;\n")
    def run(text):
        (work / "runtime.rs").write_text(text)
        subprocess.run(["rustc", "--edition=2024", "--test", "suite.rs", "-Awarnings",
                        *os.environ.get("RUSTFLAGS", "").split(), "-o", "suite"], cwd=work, check=True)
        return subprocess.run([str(work / "suite")], cwd=work, timeout=30,
                              stdout=subprocess.DEVNULL).returncode
    assert run(source) == 0, "baseline failed"
    survivors = []
    for old, new in mutations:
        if source.count(old) != 1:
            raise RuntimeError(f"Review mutation site: {old}")
        if run(source.replace(old, new)) == 0:
            survivors.append(old)
    print(f"{len(mutations)-len(survivors)}/{len(mutations)} mutations detected")
    if survivors:
        raise SystemExit(f"Survived: {survivors}")
