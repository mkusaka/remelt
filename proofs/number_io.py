"""Check notation choice, output admission and scan effects in number_io."""
from pathlib import Path
import re
import subprocess
import sys


def extract(src, start, pattern):
    # Keep literal strings intact, including the ASCII space in b' '.
    body, = re.findall(r"^ *" + re.escape(start) + r"[^\n]*\{\n(.*?)^ *\}\n(?=\n|\})", src, re.M | re.S)
    def compact(s):
        return "".join(line.strip() for line in s.splitlines())
    fields = re.split(r"(@[A-Z]+@?)", compact(pattern))
    regex = "".join(r"(\d+)" if x.startswith("@") else re.escape(x) for x in fields)
    found = re.fullmatch(regex, compact(body))
    if not found:
        raise ValueError(f"review {start} implementation")
    return tuple(map(int, found.groups()))


def notation(src, p, actual):
    digits, cutoff, adjust, untrim = extract(src, "fn general_decimal", """
        if !value.is_finite() {
            return Err("nonfinite number format");
        }
        let scientific = format!("{:.*e}", precision - @DIGITS, value);
        let (mantissa, exponent) = scientific
            .split_once('e')
            .ok_or("missing decimal exponent")?;
        let exp = exponent
            .parse::<i32>()
            .map_err(|_| "invalid decimal exponent")?;
        let trim = |s: &str| s.trim_end_matches('0').trim_end_matches('.').to_owned();
        if exp < -@CUTOFF || exp >= precision as i32 {
            return Ok(format!("{}e{exp:+03}", trim(mantissa)));
        }
        let places = (precision as i32 - @ADJUST - exp) as usize;
        let fixed = format!("{value:.places$}");
        Ok(if places == @UNTRIM { fixed } else { trim(&fixed) })
    """)
    return f"""(set-logic QF_LIA)
(declare-const exp Int)
(assert (<= (- 2147483648) exp 2147483647))
(define-fun fixed () Bool (not (or (< exp (- {cutoff})) (>= exp {actual}))))
(define-fun places () Int (- {actual} {adjust} exp))
(assert (or (distinct (- {actual} {digits}) {p-1})
            (distinct fixed (<= (- 4) exp {p-1}))
            (and fixed (or (not (<= 0 places {p+3}))
                           (distinct (+ places exp 1) {p})
                           (distinct (= places {untrim}) (= exp {p-1}))))))
"""


def output(src):
    extract(src, "pub(crate) fn charge(", """
        self.fuel = self.fuel.checked_sub(n).ok_or("out of fuel")?;
        Ok(())
    """)
    charge, window, nul = extract(src, "pub(crate) fn write_number", """
        self.charge(text.len() as u64 + @CHARGE)?;
        let out = self.access(io, text.len() + @WINDOW)?;
        for (byte, value) in out.iter_mut().zip(text.bytes().chain([@NUL])) {
            *byte = Some(value);
        }
        Ok(text.len() as u64)
    """)
    # Model one arbitrary relative index. -1 stands for uninitialized.
    return f"""(set-logic QF_LIA)
(declare-const len Int)
(declare-const fuel Int)
(declare-const capacity Int)
(declare-const i Int)
(declare-const old Int)
(declare-const byte Int)
(assert (and (<= 0 len 9223372036854775807) (<= 0 fuel 18446744073709551615)
             (<= 0 capacity) (<= (- 1) old 255) (<= 0 byte 255)))
(define-fun cost () Int (+ len {charge}))
(define-fun window () Int (+ len {window}))
(define-fun charged () Bool (>= fuel cost))
(define-fun ok () Bool (and charged (>= capacity window)))
(define-fun commit () Bool (and (> fuel len) (> capacity len)))
(define-fun written () Bool (and ok (<= 0 i) (< i window) (<= i len)))
(define-fun actual () Int (ite written (ite (= i len) {nul} byte) old))
(define-fun wanted () Int (ite (and commit (= i len)) 0
    (ite (and commit (<= 0 i) (< i len)) byte old)))
(assert (or (distinct ok commit)
            (distinct (ite charged (- fuel cost) fuel)
                      (ite (> fuel len) (- fuel len 1) fuel))
            (distinct actual wanted)))
"""


def scan(src):
    cost, stride, width, bits, nul, limit = extract(src, "fn decimal_string(", """
        let mut bytes = Vec::new();
        loop {
            self.charge(@COST)?;
            let c = self.load(gep(src, @STRIDE, @WIDTH, bytes.len() as u64)?, @BITS)? as u8;
            if c == @NUL {
                break;
            }
            if bytes.len() == @LIMIT {
                return Err("strtod input limit");
            }
            bytes.push(c);
        }
        Ok(bytes)
    """)
    null, stored, scale, out_width = extract(src, "pub(crate) fn strtod(", """
        let (number, used) = decimal_prefix(&self.decimal_string(src)?)?;
        if end != @NULL {
            self.store(end, @STORED, gep(src, @SCALE, @WIDTH, used as u64)?)?;
        }
        Ok(number.to_bits())
    """)
    # Both indices are bounded by 65536. Model the GEP signed displacement
    # independently at each call site, including possible width changes.
    def displacement(name, w):
        if not 1 <= w <= 64:
            raise ValueError("invalid GEP width")
        return f"(- (mod (+ {name} {1 << (w-1)}) {1 << w}) {1 << (w-1)})"

    # After i pushes, exactly i nonzero bytes have been read and paid for.
    # Outcomes are fuel failure, access failure, success, limit and push.
    step = f"""(set-logic QF_LIA)
(declare-const i Int)
(declare-const fuel Int)
(declare-const accessible Bool)
(declare-const b Int)
(assert (and (<= 0 i 65536) (<= i fuel 18446744073709551615) (<= 0 b 255)))
(define-fun remaining () Int (- fuel i))
(define-fun paid () Bool (>= remaining {cost}))
(define-fun next () Int (ite paid (- remaining {cost}) remaining))
(define-fun action () Int
    (ite (not paid) 0 (ite (not accessible) 1 (ite (= b {nul}) 2 (ite (= i {limit}) 3 4)))))
(define-fun expected () Int
    (ite (= fuel i) 0 (ite (not accessible) 1 (ite (= b 0) 2 (ite (< i 65536) 4 3)))))
(assert (or (distinct action expected)
            (and paid (or (distinct (* {stride} {displacement('i', width)}) i)
                          (distinct {bits} 8)))
            (distinct next (ite (= fuel i) 0 (- fuel i 1)))
            (and (= action 4) (or (>= (+ i 1) 65537) (= b 0) (distinct (+ next i 1) fuel)))
            (and (= action 2) (distinct (+ next i 1) fuel))))
"""
    # A successful scan read the NUL byte at base + size. The parsed count
    # can name that byte, or the initial address when no prefix was consumed.
    end = f"""(set-logic QF_LIA)
(declare-const base Int)
(declare-const size Int)
(declare-const used Int)
(declare-const end Int)
(assert (and (<= 0 used size 65536) (<= 0 base (+ base size) 2147483647)
             (<= 0 end 18446744073709551615)))
(define-fun offset () Int (+ base (* {scale} {displacement('used', out_width)})))
(define-fun write () Bool (distinct end {null}))
(assert (or (distinct write (> end 0))
            (and write (or (distinct {stored} 64)
                           (not (<= base offset (+ base size)))
                           (distinct (- offset base) used)))))
"""
    return step, end


def integer_formats(parser):
    # The direct literal is rendered once when parsing. The dynamic
    # formats carry one exact i32 operand to NumberIo.
    def require(part):
        if " ".join(parser.split()).count(" ".join(part.split())) != 1:
            raise ValueError(f"review integer format: {part}")

    require(r'''if name == "sprintf" && format == b"null\0" {
            Inst::NumberLiteral(dst, io, "null".into())
        } else if name == "sprintf" && format == b"%i.%i.%i\0" {
            let mut parts = [0i32; 3];
            for part in &mut parts {
                c.expect(",")?;
                c.expect("i32")?;
                c.attributes()?;
                *part = int_literal(c.next()?, 32)? as i32;
            }
            let [a, b, d] = parts;
            Inst::NumberLiteral(dst, io, format!("{a}.{b}.{d}"))
        }''')
    for fmt in ("%d", "u%04x", "%.4x", "%.4X"):
        require(f'("sprintf", b"{fmt}\\0") => ("{fmt}", Ty::Int(32)),')
    require('''if c.ty()? != ty {
            return Err("number argument type mismatch".into());
        }
        c.attributes()?;
        let arg = self.value(c, ty)?;
        Inst::NumberIo(dst, fmt, io, arg)
        }; c.expect(")")?;''')


def integers(decimal, fields):
    # Check the mathematical value supplied to the standard printers.
    # Printed lengths assume one digit for zero and minimal other digits.
    def bv(n):
        return f"(_ bv{n} 64)"

    def narrowed(width, mode):
        if width not in (8, 16, 32, 64):
            raise ValueError("unsupported integer cast")
        return f"((_ {mode}_extend {64-width}) ((_ extract {width-1} 0) arg))"

    def digits(n, radix, maximum):
        result = bv(maximum)
        for k in reversed(range(1, maximum)):
            result = f"(ite (bvult {n} {bv(radix**k)}) {bv(k)} {result})"
        return result

    errors = []
    for minimum, width in zip(fields[::2], fields[1::2], strict=True):
        errors.append(f"(distinct {narrowed(width, 'zero')} low)")
        errors.append(f"(distinct (ite (bvult hexlen {bv(minimum)}) {bv(minimum)} hexlen) "
                      f"(ite (bvult low {bv(65536)}) {bv(4)} hexlen))")
    return f"""(set-logic QF_BV)
(define-sort Word () (_ BitVec 64))
(declare-const arg Word)
(define-fun low () Word (bvand arg #x00000000ffffffff))
(define-fun signed () Word (bvashr (bvshl arg {bv(32)}) {bv(32)}))
(define-fun cast () Word {narrowed(decimal, 'sign')})
(define-fun neg () Bool (bvslt cast {bv(0)}))
(define-fun mag () Word (ite neg (bvneg cast) cast))
(define-fun length () Word (bvadd (ite neg {bv(1)} {bv(0)}) {digits('mag', 10, 10)}))
(define-fun hexlen () Word {digits('low', 16, 8)})
(assert (or (distinct cast signed) (bvugt length {bv(11)})
            (bvuge mag {bv(10000000000)}) (bvugt hexlen {bv(8)})
            {' '.join(errors)}))
"""


def queries(src):
    fields = extract(src, "pub(crate) fn number_io", """
        let text = match fmt {
            "%d" => (arg as i@DEC).to_string(),
            "u%04x" => format!("u{:0@PAD@x}", arg as u@BITS),
            "%.4x" => format!("{:0@PAD@x}", arg as u@BITS),
            "%.4X" => format!("{:0@PAD@X}", arg as u@BITS),
            "%1.15g" => general_decimal(f64::from_bits(arg), @P)?,
            "%1.17g" => general_decimal(f64::from_bits(arg), @Q)?,
            "%lg" => {
                let bytes = self.decimal_string(io)?;
                let (x, used) = decimal_prefix(&bytes)?;
                if used == @FAILED {
                    return Ok(if bytes.iter().all(|b| matches!(b, b' ' | @LO..=@HI)) {
                        u32::MAX as u64
                    } else {
                        @MISSING
                    });
                }
                self.store(arg, @BITS, x.to_bits())?;
                return Ok(@SUCCESS);
            }
            _ => return Err("unsupported number format"),
        };
        self.write_number(io, &text)
    """)
    p, q, failed, lo, hi, missing, bits, success = fields[7:]
    # Equality on each byte lifts to all(), including the empty input.
    return [notation(src, 15, p), notation(src, 17, q), output(src), f"""(set-logic QF_LIA)
(declare-const b Int)
(declare-const used Int)
(declare-const blank Bool)
(assert (and (<= 1 b 255) (<= 0 used 65536) (=> blank (= used 0))))
(define-fun whitespace () Bool (or (= b 32) (<= {lo} b {hi})))
(define-fun store () Bool (distinct used {failed}))
(define-fun result () Int (ite store {success} (ite blank 4294967295 {missing})))
(assert (or (distinct whitespace (or (= b 9) (= b 10) (= b 11) (= b 12) (= b 13) (= b 32)))
            (distinct (ite store {bits} 0) (ite (> used 0) 64 0))
            (distinct result (ite blank 4294967295 (ite (= used 0) 0 1)))))
""", *scan(src), integers(fields[0], fields[1:7])]


if __name__ == "__main__":
    src = Path("src/runtime.rs").read_text()
    parser = Path("src/variadic.rs").read_text()
    integer_formats(parser)
    for old, new in [
        ('"%d", Ty::Int(32)', '"%d", Ty::Int(64)'),
        ('"%.4X", Ty::Int(32)', '"%.4x", Ty::Int(32)'),
        ("[0i32; 3]", "[0i32; 2]"),
        ("{a}.{b}.{d}", "{a}.{d}.{b}"),
    ]:
        try:
            integer_formats(parser.replace(old, new))
        except ValueError:
            continue
        raise ValueError(f"missed format mutation: {old}")
    checks = queries(src)
    controls = []
    for index, old, new in [
        (0, "bits(arg), 15", "bits(arg), 17"),
        (1, "exp < -4", "exp < -5"),
        (0, "i32 - 1 - exp", "i32 - 0 - exp"),
        (1, "places == 0", "places == 1"),
        (2, "text.len() as u64 + 1", "text.len() as u64 + 0"),
        (2, "access(io, text.len() + 1", "access(io, text.len() + 0"),
        (2, "text.bytes().chain([0])", "text.bytes().chain([1])"),
        (3, "if used == 0", "if used == 1"),
        (3, "9..=13", "9..=12"),
        (3, "store(arg, 64", "store(arg, 32"),
        (3, "return Ok(1);", "return Ok(0);"),
        (4, "self.charge(1)?", "self.charge(0)?"),
        (4, "1, 64, bytes.len()", "1, 16, bytes.len()"),
        (4, "as u64)?, 8)? as u8", "as u64)?, 16)? as u8"),
        (4, "if c == 0", "if c == 1"),
        (4, "bytes.len() == 65536", "bytes.len() == 65535"),
        (5, "if end != 0", "if end != 1"),
        (5, "store(end, 64", "store(end, 32"),
        (5, "1, 64, used", "2, 64, used"),
        (5, "1, 64, used", "1, 17, used"),
        (6, "arg as i32", "arg as i16"),
        (6, 'u{:04x}", arg as u32', 'u{:04x}", arg as u16'),
        (6, '"{:04x}"', '"{:03x}"'),
        (6, '"{:04X}"', '"{:05X}"'),
    ]:
        controls.append(queries(src.replace(old, new))[index])
    script = "".join(q + "(check-sat)\n(reset)\n" for q in checks + controls)
    answers = subprocess.check_output([sys.argv[1], "-in"], input=script, text=True, timeout=60)
    if answers.split() != ["unsat"] * len(checks) + ["sat"] * len(controls):
        raise ValueError(f"review numeric I/O: {answers}")
    print(f"Numeric I/O: {len(checks)} checks, {len(controls)} solver and four parser controls passed")
