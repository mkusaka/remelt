"""Check the four typed sprintf path formats and their guest byte effects."""
from pathlib import Path
import re
import subprocess
import sys

FORMATS = ("%lu", "%s/", "%s/%lu", "/%lu%s")


def require(source, part):
    if " ".join(source.split()).count(" ".join(part.split())) != 1:
        raise ValueError(f"review path lowering: {part}")


def frontend(source):
    require(source, r'''else if name == "sprintf"
        && matches!( format.as_slice(), b"%lu\0" | b"%s/\0" | b"%s/%lu\0" | b"/%lu%s\0" )
        { let (fmt, types) = match format.as_slice() {''')
    require(source, '''let mut values = [Val::Imm(0); 2];
        for (&ty, value) in types.iter().zip(&mut values) {
            c.expect(",")?;
            if c.ty()? != ty { return Err("path format argument type mismatch".into()); }
            c.attributes()?;
            *value = self.value(c, ty)?;
        }
        Inst::FormatPath(dst, fmt, io, values[0], values[1])''')
    require(source, '''Inst::NumberIo(dst, fmt, io, arg)
        }; c.expect(")")?;
        if c.0.trim_start().starts_with('#') { c.next()?; }
        c.end()?; Ok(inst)''')
    # Derive the expected operand types from conversion order, including
    # the catch-all arm restricted by the four exact NUL-terminated names.
    body, = re.findall(r"let \(fmt, types\) = match format.as_slice\(\) \{(.*?)\};", source, re.S)
    arms = [line.strip() for line in body.strip().splitlines()]
    for i, (fmt, arm) in enumerate(zip(FORMATS, arms, strict=True)):
        key = '_' if i == 3 else f'b"{fmt}\\0"'
        types = ["Ty::Ptr" if t == "s" else "Ty::Int(64)" for t in re.findall("%(lu|s)", fmt)]
        if arm != f'{key} => ("{fmt}", &[{", ".join(types)}][..]),':
            raise ValueError(f"review path argument types: {arm}")


def extract(runtime):
    # The string scan and integer printer produce snapshots before the
    # destination lookup. Never assume that a path is valid UTF-8.
    body, = re.findall(r"^    pub\(crate\) fn format_path\(.*?^    }", runtime, re.M | re.S)
    template = '''pub(crate) fn format_path(&mut self, fmt: &str, dst: u64, x: u64, y: u64) -> Trap<u64> {
        let mut bytes = match fmt {
            "%lu" => x.to_string().into_bytes(),
            "%s/" | "%s/%lu" => {
                let mut path = self.decimal_string(x)?;
                path.push(b'@SEP');
                if fmt == "@APPEND" {
                    path.extend_from_slice(y.to_string().as_bytes());
                }
                path
            }
            "/%lu%s" => {
                let mut path = format!("@PREFIX{x}").into_bytes();
                path.extend_from_slice(&self.decimal_string(y)?);
                path
            }
            _ => return Err("unsupported path format"),
        };
        let len = bytes.len() as u64;
        bytes.push(@NUL);
        self.charge(len + @COST)?;
        let (index, range) = self.locate(dst, bytes.len())?;
        self.storage[index].bytes.write(range, &bytes);
        Ok(len)
    }'''
    pattern = re.escape(" ".join(template.split()))
    for field in ("@SEP", "@PREFIX"):
        pattern = pattern.replace(field, "([/.-])")
    for field in ("@NUL", "@COST"):
        pattern = pattern.replace(field, "([0-9]+)")
    match = re.fullmatch(pattern.replace("@APPEND", "(%s/(?:%lu)?)"), " ".join(body.split()))
    if not match:
        raise ValueError("review format_path byte construction")
    sep, append, prefix, nul, charge = match.groups()
    return ord(sep), append, ord(prefix), int(nul), int(charge)


def check(fmt, fields):
    sep, append, prefix, nul, charge = fields
    # Assemble an arbitrary byte of the extracted result from its parts.
    # The reference below instead uses the format's absolute byte ranges.
    if fmt == "%lu":
        parts = ["d"]
        size, value = "d", "(digit i)"
    elif fmt.startswith("%s"):
        parts = ["s", sep] + (["d"] if fmt == append else [])
        size = "(+ s 1)" if fmt == "%s/" else "(+ s 1 d)"
        value = "(ite (< i s) (path i) (ite (= i s) 47 (digit (- i s 1))))"
    else:
        parts = [prefix, "d", "s"]
        size = "(+ 1 d s)"
        value = "(ite (= i 0) 47 (ite (<= i d) (digit (- i 1)) (path (- i d 1))))"
    scan = "(+ s 1)" if "%s" in fmt else "0"
    at = "0"
    byte = str(nul)
    for part in parts:
        extent = part if isinstance(part, str) else 1
        term = {"s": "path", "d": "digit"}.get(part)
        lane = f"({term} (- i {at}))" if term else str(part)
        stop = f"(+ {at} {extent})"
        byte = f"(ite (and (<= {at} i) (< i {stop})) {lane} {byte})"
        at = stop

    return f"""(set-logic QF_UFLIA)
(declare-const i Int)
(declare-const d Int)
(declare-const s Int)
(declare-const old Int)
(declare-const fuel Int)
(declare-const capacity Int)
(declare-fun digit (Int) Int)
(declare-fun path (Int) Int)
(assert (and (<= 1 d 20) (<= 0 s 65536) (<= 0 capacity) (<= {scan} fuel 18446744073709551615)))
(define-fun len () Int {at})
(define-fun size () Int {size})
(define-fun left () Int (- fuel {scan}))
(define-fun cost () Int (+ len {charge}))
(define-fun charged () Bool (>= left cost))
(define-fun ok () Bool (and charged (>= capacity (+ len 1))))
(define-fun want () Bool (and (> left size) (> capacity size)))
(define-fun written () Int (ite (and ok (<= 0 i len)) {byte} old))
(define-fun expected () Int (ite (and want (= i size)) 0
    (ite (and want (<= 0 i) (< i size)) {value} old)))
(assert (or (not (<= 1 len 65557)) (distinct len size) (distinct ok want)
            (distinct (ite charged (- left cost) left) (ite (> left size) (- left size 1) left))
            (distinct written expected)))
"""


if __name__ == "__main__":
    parser = Path("src/variadic.rs").read_text()
    runtime = Path("src/runtime.rs").read_text()
    frontend(parser)
    require(Path("src/interpreter.rs").read_text(),
            "FormatPath(d, fmt, io, x, y) => regs[*d] = m.format_path(fmt, r(io), r(x), r(y))?,")
    require(Path("src/codegen.rs").read_text(),
            'FormatPath(d,fmt,io,x,y) => writeln!(s,"r[{d}] = m.format_path({fmt:?}, {}, {}, {})?;",expr(io),expr(x),expr(y)),')
    require(Path("src/poison.rs").read_text(),
            "FormatPath(_, _, a, b, c) => { guard(*a); guard(*b); guard(*c) }")
    require(runtime, """Self::Dense(b) => b[range].copy_from_slice(input),
        Self::Tracked(b) => { for (slot, &byte) in b[range].iter_mut().zip(input) {
            *slot = Some(byte);
        } }""")
    for old, new in [
        (r'b"%lu\0"', r'b"%lu"'), ("Ty::Int(64), Ty::Ptr", "Ty::Ptr, Ty::Int(64)"),
        ("values[0], values[1]", "values[1], values[0]"), ("if c.ty()? != ty", "if c.ty()? == ty"),
    ]:
        try:
            frontend(parser.replace(old, new))
        except ValueError:
            continue
        raise ValueError(f"missed path parser mutation: {old}")
    tests = [check(fmt, extract(runtime)) for fmt in FORMATS]
    for i, old, new in [
        (0, "bytes.push(0)", "bytes.push(1)"),
        (1, "path.push(b'/')", "path.push(b'.')"),
        (1, 'fmt == "%s/%lu"', 'fmt == "%s/"'),
        (2, 'fmt == "%s/%lu"', 'fmt == "%s/"'),
        (2, "self.charge(len + 1)", "self.charge(len + 0)"),
        (3, 'format!("/{x}")', 'format!("-{x}")'),
    ]:
        tests.append(check(FORMATS[i], extract(runtime.replace(old, new))))
    script = "".join(test + "(check-sat)\n(reset)\n" for test in tests)
    answers = subprocess.check_output([sys.argv[1], "-in"], input=script, text=True, timeout=120)
    if answers.split() != ["unsat"] * 4 + ["sat"] * 6:
        raise ValueError(f"review path formatting: {answers}")
    print("Four path formats, four parser controls and six output controls verified")
