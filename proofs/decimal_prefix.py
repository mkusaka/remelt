"""Compose maximal digit runs into the C-locale decimal prefix contract."""
from pathlib import Path
import re
import subprocess
import sys


def extract(source):
    body, = re.findall(r"^fn decimal_prefix\(bytes: &\[u8\]\) -> Trap<\(f64, usize\)> \{(.*?)^\}",
                       source, re.M | re.S)
    names = re.findall(r'eq_ignore_ascii_case\(b"([A-Za-z0-9]+)"\)', body)
    if [len(s) for s in names] != [2, 3, 3]:
        raise ValueError("review unsupported decimal prefixes")
    lo, hi = re.findall(r"b' ' \| (\d+)\.\.=(\d+)", body)[0]
    parsed, = re.findall(r"Ok\(\((value(?:\.abs\(\))?), i\)\)", body)
    empty, = re.findall(r"Ok\(\((-?0\.0), 0\)\)", body)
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
    if mantissa.is_empty() || mantissa == b"." {return Ok((EMPTY, 0));}
    i = decimal_exponent(bytes, i);
    let text = std::str::from_utf8(&bytes[start..i]).map_err(|_| "invalid strtod input")?;
    let value = text.parse::<f64>().map_err(|_| "invalid strtod decimal")?;
    Ok((PARSED, i))
    """
    expected = expected.replace("PARSED", parsed).replace("EMPTY", empty)
    for placeholder, actual in zip(("LOW", "HIGH", "HEX", "INF", "NAN"), [lo, hi, *names]):
        expected = expected.replace(placeholder, actual)
    if "".join(body.split()) != "".join(expected.split()):
        raise ValueError("review decimal prefix logic")
    return names, int(lo), int(hi), result_bits(source, parsed, empty)


def result_bits(source, parsed, empty):
    # Match the complete path from the returned pair through optional
    # end-pointer storage to the guest result. Treat the converter's
    # output as an arbitrary 64-bit word, without assuming finite values.
    body, = re.findall(r"^    pub\(crate\) fn strtod\([^\n]*\{(.*?)^    }", source, re.M | re.S)
    result, = re.findall(r"Ok\((number(?:\.abs\(\))?\.to_bits\(\)(?: \^ 1)?)\)", body)
    expected = """
        let (number, used) = decimal_prefix(&self.decimal_string(src)?)?;
        if end != 0 {
            self.store(end, 64, gep(src, 1, 64, used as u64)?)?;
        }
        Ok(RESULT)
    """
    if "".join(body.split()) != "".join(expected.replace("RESULT", result).split()):
        raise ValueError("review strtod return path")

    def magnitude(word):
        return f"(bvand {word} #x7fffffffffffffff)"

    value = {"value": "bits", "value.abs()": magnitude("bits")}[parsed]
    zero = "#x8000000000000000" if empty == "-0.0" else "#x0000000000000000"
    final = magnitude("number") if ".abs()" in result else "number"
    if result.endswith(" ^ 1"):
        final = f"(bvxor {final} #x0000000000000001)"
    return f"""(set-logic QF_BV)
(declare-const bits (_ BitVec 64))
(declare-const matched Bool)
(define-fun number () (_ BitVec 64) (ite matched {value} {zero}))
(define-fun actual () (_ BitVec 64) {final})
(define-fun wanted () (_ BitVec 64) (ite matched bits #x0000000000000000))
(assert (or (distinct ((_ extract 63 63) actual) ((_ extract 63 63) wanted))
            (distinct actual wanted) (distinct number wanted)))
"""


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


# Lengths stand for maximal runs certified separately by the decimal scanner proof.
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
(define-fun bit ((flag Bool)) Int (ite flag 1 0))
(define-fun digits () Int (+ spaces (bit sign)))
(define-fun mark () Int (+ digits whole (ite point (+ 1 fraction) 0)))
(define-fun after () Int (+ mark (bit exponent) (bit exp-sign) exp-digits))
(assert (and (<= 0 spaces) (<= 0 whole) (<= 0 fraction) (<= 0 exp-digits)
             (<= after size 18446744073709551615)
             (=> (not point) (= fraction 0))
             (=> (not exponent) (and (not exp-sign) (= exp-digits 0)))))
(define-fun empty () Bool (or (= mark digits) (and point (= mark (+ digits 1)))))
(define-fun end () Int (ite (and exponent (> exp-digits 0)) after mark))
(define-fun used () Int (ite empty 0 end))
(define-fun has-digits () Bool (or (> whole 0) (> fraction 0)))
(define-fun count () Int
  (+ spaces (bit sign) whole (bit point) fraction
     (ite (= exp-digits 0) 0 (+ 1 (bit exp-sign) exp-digits))))
(assert (or
  (distinct used (ite has-digits count 0))
  (and (not empty) (not (<= 0 spaces digits mark end size)))
  (distinct empty (not has-digits))))
"""


if __name__ == "__main__":
    source = Path("src/runtime.rs").read_text()
    names, lo, hi, result = extract(source)
    tests = [lexical(names, lo, hi), PREFIX, result,
             lexical(names, lo, hi - 1), lexical(["0h", *names[1:]], lo, hi),
             PREFIX.replace("(and point (= mark (+ digits 1)))", "false"),
             PREFIX.replace("(ite empty 0 end)", "(ite empty digits end)"),
             PREFIX.replace("(and exponent (> exp-digits 0))", "exponent")]
    for old, new, witness in [
        ("Ok((value, i))", "Ok((value.abs(), i))", "8000000000000000"),
        ("Ok(number.to_bits())", "Ok(number.abs().to_bits())", "fff0000000000000"),
        ("Ok(number.to_bits())", "Ok(number.to_bits() ^ 1)", "0000000000000001"),
        ("Ok((0.0, 0))", "Ok((-0.0, 0))", None),
    ]:
        query = extract(source.replace(old, new))[3]
        case = f"(and matched (= bits #x{witness}))" if witness else "(not matched)"
        tests.append(query + f"(assert {case})\n")
    script = "".join(q + "\n(check-sat)\n(reset)\n" for q in tests)
    answers = subprocess.check_output([sys.argv[1], "-in"], input=script, text=True, timeout=120)
    if answers.split() != ["unsat"] * 3 + ["sat"] * 9:
        raise ValueError(f"review decimal prefix: {answers}")
    print("Decimal prefixes, consumed length, exact result bits and nine controls verified")
