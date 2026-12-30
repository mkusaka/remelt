"""Extract stack checks for Kani and prove token and size properties with Z3."""
from pathlib import Path
import re
import subprocess
import sys


def method(source, name):
    pattern = rf"^    (?:pub\(crate\) )?fn {name}\([^\n]+\{{\n.*?^    \}}"
    body, = re.findall(pattern, source, re.M | re.S)
    return body


def extract(source):
    # Only the terminal mutation and the vector representation are abstracted.
    # The checked product, guard order, treatment of zero, checkpoint binding,
    # rejection gates and charge all come from the production functions.
    methods = ["mark", "stack_array", "checkpoint", "stack_save", "stack_restore",
               "charge", "check_allocation", "new_id"]
    return """
struct Count(usize);
impl Count {
    fn len(&self) -> usize { self.0 }
}

struct Projection<'a> {
    stack: &'a [(u32, usize)],
    storage: Count,
    globals: Count,
    next_id: u32,
    fuel: u64,
    live: usize,
    issued: Option<u64>,
    restored: Option<usize>,
}
impl Projection<'_> {
    fn alloc(&mut self, size: u64) -> Trap<u64> {
        self.issued = Some(size);
        Ok(size)
    }
    fn restore(&mut self, mark: usize) {
        self.restored = Some(mark);
    }
""" + "\n".join(method(source, name) for name in methods) + "\n}\n"


def check(z3, text, expected):
    result = subprocess.check_output([z3, "-in"], input=text, text=True, timeout=45)
    if result.split() != expected:
        raise ValueError(f"expected {expected}, got {result}")


def tokens(z3, source):
    expr, = re.findall(
        r"\n        (0x[0-9a-fA-F_]+ \+ \(u64::from\(id\) << \d+\) \+ depth as u64)\n",
        method(source, "checkpoint"))
    tag, shift = re.fullmatch(
        r"(0x[0-9a-fA-F_]+) \+ \(u64::from\(id\) << (\d+)\) \+ depth as u64", expr).groups()
    mask, = re.findall(r"let depth = \(token & (0x[0-9a-fA-F_]+)\) as usize;",
                       method(source, "stack_restore"))
    # Use a 65-bit sum to catch a potential overflow in the Rust addition.
    query = f"""(set-logic QF_BV)
(declare-const id (_ BitVec 31))
(declare-const depth (_ BitVec 17))
(assert (bvule depth (_ bv65536 17)))
(define-fun wide () (_ BitVec 65)
    (bvadd (_ bv{int(tag, 16)} 65)
        (bvadd (bvshl ((_ zero_extend 34) id) (_ bv{int(shift)} 65))
               ((_ zero_extend 48) depth))))
(define-fun token () (_ BitVec 64) ((_ extract 63 0) wide))
(assert (or (distinct ((_ extract 64 64) wide) #b0)
            (distinct ((_ extract 63 48) token) #x9000)
            (distinct ((_ extract 47 17) token) id)
            (distinct (bvand token (_ bv{int(mask, 16)} 64)) ((_ zero_extend 47) depth))))
(check-sat)
"""
    check(z3, query, ["unsat"])
    check(z3, query.replace(
        "(_ bv17 65)", "(_ bv16 65)"), ["sat"])
    check(z3, query.replace("(_ bv131071 64)", "(_ bv65535 64)"), ["sat"])


def admission(z3, source):
    # Check the link to the production policy before mapping the checked
    # operations onto mathematical integers. Every nonnegative byte count is quantified, including all
    # products beyond the u64 range.
    required = [
        "let size = bytes.checked_mul(count).ok_or(\"allocation overflow\")?;",
        "self.check_allocation(usize::try_from(size).map_err(|_| \"allocation size\")?)?;",
        "self.new_id()?;",
        "self.charge(size)?;",
        "self.alloc(size)",
    ]
    if list(map(str.strip, method(source, "stack_array").splitlines()[1:-1])) != required:
        raise ValueError("review stack_array admission")
    query = """(set-logic QF_LIA)
(declare-const amount Int)
(declare-const live Int)
(declare-const objects Int)
(declare-const last Int)
(declare-const fuel Int)
(assert (and (<= 0 amount)
             (<= 0 live 16777216) (<= 0 objects 65536)
             (<= 0 last 2147483647) (<= 0 fuel 18446744073709551615)))
(define-fun guards () Bool
 (and (<= amount 18446744073709551615) (<= amount (- 16777216 live))
      (< objects 65536) (< last 2147483647) (<= amount fuel)))
(define-fun fits () Bool
 (and (<= (+ amount live) 16777216) (<= (+ objects 1) 65536)
      (< (+ last 1) 2147483648) (>= (- fuel amount) 0)))
(assert (distinct guards fits))
(check-sat)
"""
    check(z3, query, ["unsat"])
    check(z3, query.replace("(< objects 65536)", "(<= objects 65536)"), ["sat"])
    check(z3, query.replace("(< last 2147483647)", "true"), ["sat"])


if __name__ == "__main__":
    src = Path("src/runtime.rs").read_text()
    if sys.argv[1] == "--extract":
        print(extract(src))
    else:
        tokens(sys.argv[1], src)
        admission(sys.argv[1], src)
        print("Stack tag, depth, checked admission and negative controls passed")
