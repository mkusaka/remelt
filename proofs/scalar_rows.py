"""Check the dimension bound and size induction for nested scalar arrays."""
from pathlib import Path
import re
import subprocess
import sys


def compact(text):
    return "".join(text.split())


def extract(source):
    row, = re.findall(r"^fn scalar_row\(.*?^}", source, re.M | re.S)
    array, = re.findall(r"^fn constant_array\(.*?^}", source, re.M | re.S)
    limit, zero = re.search(r"if dims.len\(\) == (\d+).*?if n == (\d+)", row, re.S).groups()
    # Capture the whole predicate, including its nested type patterns.
    types, leaf = re.findall(r"if !matches!\(ty, ([^\n]*)\) \{", row + array)
    inner, outer = re.findall(r"\.filter\(\|&?n\| \*?n (<=|<) budget\)", array)
    compare, = re.findall(r"scalar_row\(&mut probe\)\? (!=|==) row", array)
    endian, = re.findall(r"bits\.to_(le|be)_bytes\(\)", array)
    expected = """fn scalar_row(c: &mut Cursor<'_>) -> Parsed<(Vec<usize>, Ty)> {
        let mut dims = Vec::new();
        loop {
            c.expect("[")?;
            if dims.len() == LIMIT {return Err("global array nesting limit".into());}
            let n = c.next()?.parse::<usize>().map_err(|_| "invalid row length")?;
            if n == ZERO {return Err("expected nonempty scalar row".into());}
            dims.push(n);
            c.expect("x")?;
            if c.peek() != Some("[") {break;}
        }
        let ty = c.ty()?;
        if !matches!(ty, TYPES) {return Err("expected nonempty scalar row".into());}
        for _ in &dims {c.expect("]")?;}
        Ok((dims, ty))
    }"""
    if compact(row) != compact(expected.replace("LIMIT", limit).replace("ZERO", zero).replace("TYPES", types)):
        raise ValueError("review scalar row parsing")
    nested = """if c.peek() == Some("[") {
        let row = scalar_row(c)?;
        c.expect("]")?;
        let size = row.0.iter().try_fold(row.1.bytes()?, |size, n| size.checked_mul(*n))
            .and_then(|n| n.checked_mul(count)).filter(|&n| n REL budget)
            .ok_or("global byte budget exceeded")?;
        if c.take("zeroinitializer") {return Ok(vec![0; size]);}
        let mut data = Vec::with_capacity(size);
        c.expect("[")?;
        for i in 0..count {
            if i > 0 {c.expect(",")?;}
            let mut probe = *c;
            if scalar_row(&mut probe)? CMP row {return Err("global row shape mismatch".into());}
            data.extend(constant_array(c, size - data.len(), env)?);
        }
        c.expect("]")?;
        return Ok(data);
    }
    let ty = c.ty()?;
    if !matches!(ty, LEAF) {return Err("unsupported constant element width".into());}
    let width = ty.bits();
    let bytes = ty.bytes()?;
    let size = count.checked_mul(bytes).filter(|n| *n TEST budget)
        .ok_or("global byte budget exceeded")?;
    """
    nested = nested.replace("REL", inner).replace("TEST", outer).replace("CMP", compare).replace("LEAF", leaf)
    for part in [nested, 'if c.ty()? != ty {return Err("global element type mismatch".into());}',
                 "Ty::Ptr => env.pointer(c)?,", "data.resize(size, 0);",
                 f"data.extend_from_slice(&bits.to_{endian}_bytes()[..bytes]);",
                 "byte_string(c, &mut data, size)?;"]:
        if compact(array).count(compact(part)) != 1:
            raise ValueError(f"review byte or shape check: {part}")
    code = compact(source)
    for part in ["#[derive(Clone, Copy, Debug, PartialEq, Eq)] enum Ty {",
                 "Self::Ptr | Self::Addr1 => 64,",
                 "Self::Int(w) | Self::Float(w) | Self::Byte(w) => w,",
                 "Ok(self.bits().div_ceil(8) as usize)",
                 "let mut budget: usize = 1024 * 1024;",
                 "if out.len() != expected {return Err(\"byte string too short\".into());}"]:
        if compact(part) not in code:
            raise ValueError(f"review scalar layout: {part}")
    return int(limit), int(zero), types, leaf, inner, outer, compare, endian


def allowed(pattern):
    ty = re.fullmatch(r"Ty::Int\(([0-9 |]+)\) \| Ty::Float\(([0-9 |]+)\)( \| Ty::Ptr)?", pattern)
    ints, floats, ptr = ty.groups()
    cases = ["(= kind 2)"] if ptr else []
    for k, widths in enumerate([ints, floats]):
        cases.extend(f"(and (= kind {k}) (= w {int(n)}))" for n in widths.split("|"))
    return f"(or {' '.join(cases)})"


def admission(info):
    limit, zero, types, leaf, _, _, compare, _ = info
    # Ty equality includes the discriminant. Vec equality checks length
    # and all corresponding extents. Abstract both as independent facts.
    reject = "(not same)" if compare == "!=" else "same"
    return f"""(set-logic QF_LIA)
(declare-const depth Int)
(declare-const n Int)
(declare-const kind Int)
(declare-const w Int)
(declare-const extents Bool)
(declare-const element Bool)
(assert (and (<= 0 depth 15) (<= 0 n 18446744073709551615) (<= 0 w 4294967295)))
(define-fun valid () Bool
  (or (= kind 2) (and (= kind 0) (or (= w 8) (= w 16)))
      (and (or (= kind 0) (= kind 1)) (or (= w 32) (= w 64)))))
(define-fun same () Bool (and extents element))
(assert (or (distinct (distinct depth {limit}) (<= (+ depth 2) 16))
            (distinct (distinct n {zero}) (> n 0))
            (distinct {allowed(types)} valid)
            (distinct {allowed(leaf)} valid)
            (distinct {reject} (or (not extents) (not element)))))
"""


def size_step(info):
    # An arbitrary successful partial product r and an arbitrary extent n.
    # Inner n is positive. The outer count can be zero after a checked row.
    inner, outer = info[4:6]
    return f"""(set-logic QF_NIA)
(declare-const r Int)
(declare-const n Int)
(declare-const budget Int)
(declare-const i Int)
(define-fun max () Int 18446744073709551615)
(assert (and (<= 1 r max) (<= 0 n max) (<= 0 budget 1048576) (<= 0 i n)))
(define-fun size () Int (* r n))
(define-fun used () Int (* r i))
(define-fun checked () Bool (<= size max))
(define-fun ok () Bool (and checked ({inner} size budget)))
(assert (or (and (> n 0) (< size r))
            (distinct ok (<= size budget))
            (distinct (and checked ({outer} size budget)) (<= size budget))
            (and ok (or (not (<= 0 used size))
                        (and (< i n) (or (> r (- size used))
                                         (distinct (+ used r) (* (+ i 1) r))))
                        (and (= i n) (distinct used size))))))
"""


def bytes_query(info):
    terms = []
    for width in (8, 16, 32, 64):
        for i in range(width // 8):
            j = i if info[-1] == "le" else 7 - i
            terms.append(f"(distinct ((_ extract {8*j+7} {8*j}) bits) "
                         f"((_ extract 7 0) (bvlshr bits (_ bv{8*i} 64))))")
    return f"""(set-logic QF_BV)
(declare-const bits (_ BitVec 64))
(assert (or {' '.join(terms)}))
"""


def scalar_global(source):
    # Model parsed literal bits as arbitrary words. This includes signed
    # zero and NaN payloads without assuming a host floating-point mode.
    body, = re.findall(r"^fn constant_global\(.*?^}", source, re.M | re.S)
    template = '''} else if c.peek() == Some("[") {
        constant_array(&mut c, budget, env)?
    } else {
        let ty = c.ty()?;
        if !matches!(ty, Ty::Int(8 | 16 | 32 | 64) | Ty::Float(32 | 64)) {
            return Err("unsupported global width".into());
        }
        let n = ty.bytes()?;
        if n @LIMIT budget {return Err("global byte budget exceeded".into());}
        let bits = if c.take("zeroinitializer") {
            @ZERO
        } else if matches!(ty, Ty::Float(_)) {
            let Val::Imm(bits) = float_constant(c.next()?, ty.bits())? else {
                return Err("expected floating constant".into());
            };
            bits
        } else {
            int_literal(c.next()?, ty.bits())?
        };
        bits.to_@ENDIAN_bytes()[..n].to_vec()
    };
    let mut aligned = false;'''
    pattern = re.escape(compact(template)).replace("@LIMIT", "(>|>=)")
    pattern = pattern.replace("@ZERO", "([01])").replace("@ENDIAN", "(le|be)")
    (limit, zero, endian), = re.findall(pattern, compact(body))
    reject = "bvugt" if limit == ">" else "bvuge"
    terms = []
    for size in (4, 8):
        # Reconstruct a little-endian guest load from the selected prefix.
        order = range(size) if endian == "le" else range(7, 7 - size, -1)
        parts = [f"((_ extract {8*i+7} {8*i}) stored)" for i in order]
        word = parts[0]
        for part in parts[1:]:
            word = f"(concat {part} {word})"
        terms.append(f"""(let ((fits (bvuge budget (_ bv{size} 64))))
            (or (= fits ({reject} (_ bv{size} 64) budget))
                (and fits (distinct {word}
                    (ite clear (_ bv0 {8*size}) ((_ extract {8*size-1} 0) literal))))))""")
    return f"""(set-logic QF_BV)
(declare-const literal (_ BitVec 64))
(declare-const budget (_ BitVec 64))
(declare-const clear Bool)
(define-fun stored () (_ BitVec 64) (ite clear (_ bv{zero} 64) literal))
(assert (or {' '.join(terms)}))
"""


def check_scalar_globals(src, solver):
    checks = [scalar_global(src)]
    for before, after in [
        ("n > budget", "n >= budget"),
        ('c.take("zeroinitializer") {\n            0', 'c.take("zeroinitializer") {\n            1'),
        ("bits.to_le_bytes()[..n]", "bits.to_be_bytes()[..n]"),
    ]:
        checks.append(scalar_global(src.replace(before, after)))
    script = "".join(q + "(check-sat)\n(reset)\n" for q in checks)
    answers = subprocess.check_output([solver, "-in"], input=script, text=True, timeout=30)
    if answers.split() != ["unsat", "sat", "sat", "sat"]:
        raise ValueError(f"review scalar globals: {answers}")
    print("Floating global byte order, zero fill, budget and three controls verified")


def byte_string(source):
    body, = re.findall(r"^fn byte_string\(.*?^}", source, re.M | re.S)
    template = r'''fn byte_string(c: &mut Cursor<'_>, out: &mut Vec<u8>, expected: usize) -> Parsed<()> {
        let raw = c.0.trim_start().strip_prefix("c\"").ok_or("expected byte string")?;
        let (text, tail) = raw.split_once('"').ok_or("unterminated byte string")?;
        let mut chars = text.bytes();
        while let Some(b) = chars.next() {
            if out.len() @CAP expected {return Err("byte string too long".into());}
            if b @RAW b'\\' {
                out.push(b);
                continue;
            }
            let first = chars.next().ok_or("incomplete byte escape")?;
            if first @PAIR b'\\' {
                out.push(first);
                continue;
            }
            let second = chars.next().ok_or("incomplete byte escape")?;
            let hex = |n: u8| char::from(n).to_digit(@RADIX).ok_or("invalid byte escape");
            out.push(((hex(@HIGH)? << @SHIFT) | hex(@LOW)?) as u8);
        }
        if out.len() @FINAL expected {return Err("byte string too short".into());}
        c.0 = tail;
        Ok(())
    }'''
    pattern = re.escape(compact(template))
    for field in ("CAP", "RAW", "PAIR", "FINAL"):
        pattern = pattern.replace("@" + field, "(==|!=)")
    for field in ("HIGH", "LOW"):
        pattern = pattern.replace("@" + field, "(first|second)")
    for field in ("RADIX", "SHIFT"):
        pattern = pattern.replace("@" + field, "([0-9]+)")
    hit = re.fullmatch(pattern, compact(body))
    if not hit:
        raise ValueError("review byte string loop")
    cap, raw, pair, radix, high, shift, low, final = hit.groups()
    if not 2 <= int(radix) <= 36 or int(shift) >= 32:
        raise ValueError("unsupported byte escape parameters")

    # The loop starts with no output and only pushes below capacity.
    # Its two equality tests therefore distinguish exactly these states.
    if cap != "==" or final != "!=":
        return False
    slash = ord("\\")
    # Model char::to_digit's ASCII domain and the Option failure path.
    digits = {}
    for i, c in enumerate(b"0123456789abcdefghijklmnopqrstuvwxyz"[:int(radix)]):
        digits[c] = i
        if c >= 97:
            digits[c-32] = i

    def step(b, a=None, z=None):
        if (b == slash) == (raw == "=="):
            return 1, b
        if a is None:
            return None
        if (a == slash) == (pair == "=="):
            return 2, a
        if z is None or a not in digits or z not in digits:
            return None
        values = {"first": digits[a], "second": digits[z]}
        return 3, ((values[high] << int(shift)) | values[low]) & 255

    # Construct a reference table from all byte values and spelling cases.
    table = {}
    for value in range(256):
        if value != slash and step(value) != (1, value):
            return False
        for a in ("x", "X"):
            for b in ("x", "X"):
                text = format(value >> 4, a) + format(value & 15, b)
                table[tuple(text.encode())] = (3, value)
    if step(slash) is not None:
        return False
    for a in range(256):
        doubled = (2, slash) if a == slash else None
        if step(slash, a) != doubled:
            return False
        for z in range(256):
            if step(slash, a, z) != (doubled or table.get((a, z))):
                return False
    return True


def check_strings(src):
    if not byte_string(src):
        raise ValueError("byte string transition mismatch")
    for before, after in [
        ("out.len() == expected", "out.len() != expected"),
        ("out.len() != expected", "out.len() == expected"),
        ("if b != b'", "if b == b'"),
        ("if first == b'", "if first != b'"),
        ("to_digit(16)", "to_digit(15)"),
        ("hex(first)? << 4", "hex(second)? << 4"),
        ("hex(first)? << 4", "hex(first)? << 3"),
        ("| hex(second)?", "| hex(first)?"),
    ]:
        if byte_string(src.replace(before, after)):
            raise ValueError(f"undetected byte string mutation: {before}")
    print("Byte string transitions and eight controls verified")


if __name__ == "__main__":
    src = Path("src/parser.rs").read_text()
    check_strings(src)
    check_scalar_globals(src, sys.argv[1])
    info = extract(src)
    tests = [admission(info), size_step(info), bytes_query(info)]
    for model, before, after in [
        (admission, "dims.len() == 15", "dims.len() == 16"),
        (admission, "if n == 0", "if n == 1"),
        (admission, "Ty::Float(32 | 64) | Ty::Ptr)", "Ty::Float(32 | 64))"),
        (admission, "Ty::Int(8 | 16 | 32 | 64)", "Ty::Int(8 | 16 | 32 | 63)"),
        (admission, "probe)? != row", "probe)? == row"),
        (size_step, "|&n| n <= budget", "|&n| n < budget"),
        (size_step, "|n| *n <= budget", "|n| *n < budget"),
        (bytes_query, "bits.to_le_bytes()", "bits.to_be_bytes()"),
    ]:
        test = model(extract(src.replace(before, after)))
        if model == size_step:
            test += "(assert (and (= r 8) (= n 2) (= budget 16)))\n"
        tests.append(test)
    script = "".join(test + "(check-sat)\n(reset)\n" for test in tests)
    answers = subprocess.check_output([sys.argv[1], "-in"], text=True, timeout=120, input=script)
    if answers.split() != ["unsat"] * 3 + ["sat"] * 8:
        raise ValueError(f"review scalar row checks: {answers}")
    print("Nested scalar row admission, byte sizes, encoding and eight controls verified")
