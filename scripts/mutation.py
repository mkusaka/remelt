"""Run a small deterministic mutation suite against the runtime property tests."""
import os
from pathlib import Path
import subprocess
import tempfile

from review_mutants import replay, review

root = Path(__file__).resolve().parent.parent
source = (root / "src/runtime.rs").read_text()
review(source, (root / ".cargo/mutants.toml").read_text())
replay(source)
mutations = [
    ('b.iter_mut().zip((value & mask(width)).to_le_bytes())', 'b.iter_mut().zip(value.to_le_bytes())'),
    ('&(value & mask(width)).to_le_bytes()[..n]', '&value.to_le_bytes()[..n]'),
    ("&& matches!(to.bytes, Cells::Dense(_))", "&& true"),
    ('n == cells.len()', 'n <= cells.len()'),
    ('(9..=256).contains(&n)', '(9..256).contains(&n)'),
    ('(9..=256).contains(&n)', '(8..=256).contains(&n)'),
    ('cells.iter().copied().collect::<Option<Vec<_>>>()',
     'cells.iter().copied().rev().collect::<Option<Vec<_>>>()'),
    ('cells.iter().copied().collect::<Option<Vec<_>>>()',
     'Some(cells.iter().copied().map(Option::unwrap_or_default).collect::<Vec<_>>())'),
    ('((u128::from(a) * u128::from(b)) >> 64)', '((u128::from(a) * u128::from(b)) >> 63)'),
    ('magnitude > infinity {', 'magnitude >= infinity {'),
    ('magnitude >= normal {', 'magnitude > normal {'),
    ('magnitude & (normal >> 1)', 'magnitude & (normal >> 2)'),
    ('flag & classes != 0', 'flag | classes != 0'),
    ("!byte.is_ascii_digit()", "!byte.is_ascii_digit() || *byte == b'0'"),
    ("!byte.is_ascii_digit()", "!byte.is_ascii_digit() || *byte == b'9'"),
    ('if end == start { mark } else { end }', 'if end == start { end } else { mark }'),
    ('self.store(end, 64, gep(src, 1, 64, used as u64)?)?', 'self.store(end, 64, src)?'),
    ('if exp < -4 || exp >= precision as i32', 'if exp <= -4 || exp >= precision as i32'),
    ('if exp < -4 || exp >= precision as i32', 'if exp < -4 || exp > precision as i32'),
    ('if places == 0 { fixed } else { trim(&fixed) }', 'trim(&fixed)'),
    ('self.charge(text.len() as u64 + 1)?', 'self.charge(text.len() as u64)?'),
    ('Ok((value, i))', 'Ok((value.clamp(f64::MIN, f64::MAX), i))'),
    ('if mantissa.is_empty() || mantissa == b"."', 'if mantissa.is_empty()'),
    ('let mut start = mark + 1;', 'let mut start = mark;'),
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
    ("Ok(self.next_id + 1)", "Ok(self.next_id + 0)"),
    ("mark..self.stack.len()", "self.stack.len()..self.stack.len()"),
    ("bytes.checked_mul(count)", "Some(bytes.wrapping_mul(count))"),
    ("self.charge(size)?;\n        self.alloc(size)", "self.charge(0)?;\n        self.alloc(size)"),
    ("depth < floor || depth > self.mark()", "depth > self.mark()"),
    ("depth < floor || depth > self.mark()", "depth <= floor || depth > self.mark()"),
    ("token & 0x1ffff", "token & 0xffff"),
    ("token != Self::checkpoint(id, depth)", "false"),
    ("u64::from(id) << 17", "u64::from(id) << 16"),
    ("self.restore(depth);", "self.restore(0);"),
    ("!(1..=15).contains(&tag)", "!(1..=16).contains(&tag)"),
    ("object.exception_tag != 0", "false"),
    ("1..=14 => Ok(ptr)", "0..=14 => Ok(ptr)"),
    ("1..=14 => Ok(ptr)", "1..=13 => Ok(ptr)"),
    ("15 => self.load(ptr, 64)", "15 => Ok(ptr)"),
    ("15 => self.load(ptr, 64)", "15 => self.load(ptr, 32)"),
    ("a.exception_tag = 0;", ""),
    ("object.bytes.len() != usize::from(bytes)", "false"),
    ("object.exception_tag = tag;", "object.exception_tag = 1;"),
    ("if tag == 0 {", "if tag == 1 {"),
    ("mask & (1u16 << tag)", "mask | (1u16 << tag)"),
    ("mask & (1u16 << tag)", "mask & (1u16 >> tag)"),
    ("Some(other) = fallback {\n            other", "Some(_other) = fallback {\n            tag"),
    ("float_value(a, w)?.trunc()", "float_value(a, w)?.floor()"),
    ("(lower..limit).contains(&n)", "(lower..=limit).contains(&n)"),
    ('let is_signed = op == "fptosi";', 'let is_signed = op == "fptoui";'),
    ("((a & mask(w)) as f32)", "((a & mask(w)) as f64 as f32)"),
    ("a.is_nan() || b.is_nan()", "a.is_nan() && b.is_nan()"),
    ("!unordered && a != b", "a != b"),
    ("f32::from_bits(value as u32).round_ties_even()", "f32::from_bits(value as u32).round()"),
    ("f64::from_bits(value).round_ties_even()", "f64::from_bits(value).round()"),
    ("f32::from_bits(a as u32)\n                .mul_add(f32::from_bits(b as u32), f32::from_bits(c as u32))",
     "(f32::from_bits(a as u32) * f32::from_bits(b as u32) + f32::from_bits(c as u32))"),
    ("f64::from_bits(a)\n            .mul_add(f64::from_bits(b), f64::from_bits(c))",
     "(f64::from_bits(a) * f64::from_bits(b) + f64::from_bits(c))"),
]

with tempfile.TemporaryDirectory() as tmp:
    work = Path(tmp)
    for name in ["properties.rs", "global_tests.rs", "float_tests.rs",
                 "template_tests.rs", "copy_prefix.rs", "saved_location.rs", "loop_load.rs"]:
        (work / name).write_bytes((root / "src" / name).read_bytes())
    (work / "suite.rs").write_text("#![forbid(unsafe_code)]\nmod runtime; mod properties; mod global_tests; mod float_tests;\n")
    def run(text):
        (work / "runtime.rs").write_text(text)
        subprocess.run(["rustc", "--edition=2024", "--test", "suite.rs", "-Awarnings",
                        *os.environ.get("RUSTFLAGS", "").split(), "-o", "suite"], cwd=work, check=True)
        return subprocess.run([str(work / "suite")], cwd=work, timeout=30,
                              stdout=subprocess.DEVNULL).returncode
    if run(source) != 0:
        raise SystemExit("baseline failed")
    survivors = []
    for old, new in mutations:
        if source.count(old) != 1:
            raise RuntimeError(f"Review mutation site: {old}")
        if run(source.replace(old, new)) == 0:
            survivors.append(old)
    print(f"{len(mutations)-len(survivors)}/{len(mutations)} mutations detected")
    if survivors:
        raise SystemExit(f"Survived: {survivors}")
