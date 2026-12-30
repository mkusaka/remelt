"""Compose maximal digit runs into the C-locale decimal prefix contract."""
from pathlib import Path
import re
import subprocess
import sys


def extract():
    source = Path("src/runtime.rs").read_text()
    body, = re.findall(r"^fn decimal_prefix\(bytes: &\[u8\]\) -> Trap<\(f64, usize\)> \{(.*?)^\}",
                       source, re.M | re.S)
    names = re.findall(r'eq_ignore_ascii_case\(b"([A-Za-z0-9]+)"\)', body)
    if [len(s) for s in names] != [2, 3, 3]:
        raise ValueError("review unsupported decimal prefixes")
    lo, hi = re.findall(r"b' ' \| (\d+)\.\.=(\d+)", body)[0]
    expected = """
    let start = bytes.iter().take_while(|&&b| matches!(b, b' ' | LOW..=HIGH)).count();
    let mut i = start;
    if matches!(bytes.get(i), Some(b'+' | b'-')) {i += 1;}
    let tail = &bytes[i..];
    if tail.get(..2).is_some_and(|s| s.eq_ignore_ascii_case(b"HEX"))
        || tail.get(..3).is_some_and(|s| s.eq_ignore_ascii_case(b"INF") || s.eq_ignore_ascii_case(b"NAN"))
    {return Err("unsupported strtod syntax");}
    let digits = i;
    i = decimal_digits(bytes, i);
    if bytes.get(i) == Some(&b'.') {i = decimal_digits(bytes, i + 1);}
    let mantissa = &bytes[digits..i];
    if mantissa.is_empty() || mantissa == b"." {return Ok((0.0, 0));}
    i = decimal_exponent(bytes, i);
    let text = std::str::from_utf8(&bytes[start..i]).map_err(|_| "invalid strtod input")?;
    let value = text.parse::<f64>().map_err(|_| "invalid strtod decimal")?;
    if !value.is_finite() || (value == 0.0 && mantissa.iter().any(|b| matches!(b, b'1'..=b'9'))) {
        return Err("strtod out of range");
    }
    Ok((value, i))
    """
    for placeholder, actual in zip(("LOW", "HIGH", "HEX", "INF", "NAN"), [lo, hi, *names]):
        expected = expected.replace(placeholder, actual)
    if "".join(body.split()) != "".join(expected.split()):
        raise ValueError("review decimal prefix logic")
    return names, int(lo), int(hi)


def lexical(names, lo, hi):
    # A missing suffix byte is -1. Thus a short prefix cannot match.
    def term(name):
        args = " ".join(f"(= (fold {var}) {ord(c.lower())})" for var, c in zip("abc", name))
        return f"(and {args})"

    patterns = " ".join(map(term, names))
    return f"""(set-logic QF_LIA)
(declare-const a Int)
(declare-const b Int)
(declare-const c Int)
(assert (and (<= -1 a 255) (<= -1 b 255) (<= -1 c 255)
             (=> (= a -1) (= b -1)) (=> (= b -1) (= c -1))))
(define-fun fold ((x Int)) Int (ite (<= 65 x 90) (+ x 32) x))
(define-fun unsupported () Bool (or {patterns}))
(define-fun hex () Bool (and (= a 48) (or (= b 88) (= b 120))))
(define-fun inf () Bool
  (and (or (= a 73) (= a 105)) (or (= b 78) (= b 110)) (or (= c 70) (= c 102))))
(define-fun nan () Bool
  (and (or (= a 78) (= a 110)) (or (= b 65) (= b 97)) (or (= c 78) (= c 110))))
(assert (or
  (distinct unsupported (or hex inf nan))
  (distinct (or (= a 32) (<= {lo} a {hi}))
            (or (= a 32) (= a 9) (= a 10) (= a 11) (= a 12) (= a 13)))))
"""


# lengths stand for maximal runs certified separately by the decimal
# scanner proof. Class 0 is either signed zero, 1 finite nonzero, 2 nonfinite.
PREFIX = """(set-logic QF_LIA)
(declare-const size Int)
(declare-const spaces Int)
(declare-const sign Bool)
(declare-const whole Int)
(declare-const point Bool)
(declare-const fraction Int)
(declare-const exponent Bool)
(declare-const exp-sign Bool)
(declare-const exp-digits Int)
(declare-const nonzero Bool)
(declare-const class Int)
(define-fun bit ((flag Bool)) Int (ite flag 1 0))
(define-fun digits () Int (+ spaces (bit sign)))
(define-fun mark () Int (+ digits whole (ite point (+ 1 fraction) 0)))
(define-fun after () Int (+ mark (bit exponent) (bit exp-sign) exp-digits))
(assert (and (<= 0 spaces) (<= 0 whole) (<= 0 fraction) (<= 0 exp-digits)
             (<= after size 18446744073709551615) (<= 0 class 2)
             (=> (not point) (= fraction 0))
             (=> (not exponent) (and (not exp-sign) (= exp-digits 0)))
             (=> nonzero (> (+ whole fraction) 0))))
(define-fun empty () Bool (or (= mark digits) (and point (= mark (+ digits 1)))))
(define-fun end () Int (ite (and exponent (> exp-digits 0)) after mark))
(define-fun used () Int (ite empty 0 end))
(define-fun rejected () Bool
  (and (not empty) (or (= class 2) (and (= class 0) nonzero))))
(define-fun has-digits () Bool (or (> whole 0) (> fraction 0)))
(define-fun count () Int
  (+ spaces (bit sign) whole (bit point) fraction
     (ite (= exp-digits 0) 0 (+ 1 (bit exp-sign) exp-digits))))
(assert (or
  (distinct used (ite has-digits count 0))
  (and (not empty) (not (<= 0 spaces digits mark end size)))
  (distinct rejected (and has-digits (or (> class 1) (and nonzero (< class 1)))))))
"""


if __name__ == "__main__":
    names, lo, hi = extract()
    tests = [lexical(names, lo, hi), PREFIX,
             lexical(names, lo, hi - 1), lexical(["0h", *names[1:]], lo, hi),
             PREFIX.replace("(and point (= mark (+ digits 1)))", "false"),
             PREFIX.replace("(ite empty 0 end)", "(ite empty digits end)"),
             PREFIX.replace("(and exponent (> exp-digits 0))", "exponent"),
             PREFIX.replace("(and (= class 0) nonzero)", "(= class 0)")]
    script = "".join(q + "\n(check-sat)\n(reset)\n" for q in tests)
    answers = subprocess.check_output([sys.argv[1], "-in"], input=script, text=True, timeout=120)
    if answers.split() != ["unsat"] * 2 + ["sat"] * 6:
        raise ValueError(f"review decimal prefix: {answers}")
    print("Decimal input prefixes, consumed length and six negative controls verified")
