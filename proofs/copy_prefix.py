"""Pointwise induction for the guarded forward copy prefix.

Memory cells are arbitrary integers, including a distinguished uninitialized
value. P is the reference stream. On forward overlap its first gap cells
come from the original source and P(i + gap) = P(i). Each induction step
instantiates its invariant at an arbitrary affected or preserved cell.
Validated ranges, the matcher and runtime copy semantics are premises.
"""
from pathlib import Path
import subprocess
import sys


def require(path, *fragments):
    body = " ".join(Path(path).read_text().split())
    for text in fragments:
        if body.count(text) != 1:
            raise SystemExit(f"Review {path}: {text}")


require("src/copy_loop.rs",
        "let cost = insts.len() as u64 + if loads { 0 } else { step };",
        "r[{src}]+=advance; r[{dst}]+=advance;",
        "copy_prefix(m,r[{src}],r[{dst}],r[{limit}],{step},{cost},{loads})?")
require("src/copy_prefix.rs",
        "let iterations = (end - dst - 1) / stride; let bytes = iterations * stride;",
        "let fuel = iterations * cost; if fuel > m.fuel { return Ok(0); }",
        "if loads && let Cells::Tracked(b) = &m.storage[s].bytes "
        "&& b[from.start..from.start + initial] .iter() .any(Option::is_none) { return Ok(0); }",
        "if s == d && gap < stride as usize { return Ok(0); }",
        "if s == d && from.start < to.start { gap.min(from.len()) } else { from.len() }",
        "if readonly_id((src >> 32) as u32) { "
        "if Machine::global_slice(&m.globals, src, bytes as usize).is_err() { return Ok(0); } "
        "m.charge(fuel - bytes)?; m.copy(dst, src, bytes, false)?; return Ok(bytes); }",
        "m.charge(fuel - bytes)?; if initial == from.len()",
        "if initial == from.len() { m.copy(dst, src, bytes, true)?; }",
        "while done < bytes { let n = (bytes - done).min(initial as u64 + done); "
        "m.copy(dst + done, src, n, false)?; done += n; }")

queries = []


def check(name, assumptions, claim, expected="unsat"):
    queries.append((name, expected, f"""
(reset)
(set-option :timeout 5000)
(declare-const delta Int)
(declare-const k Int)
(declare-const stride Int)
(declare-const cost Int)
(declare-const bytes Int)
(declare-const fuel Int)
(declare-const done Int)
(declare-const n Int)
(declare-const i Int)
(declare-const gap Int)
(declare-const d Int)
(declare-const s Int)
(declare-fun old (Int) Int)
(declare-fun mem (Int) Int)
(declare-fun p (Int) Int)
(define-fun shift () Int (+ gap done))
(define-fun updated ((x Int)) Int
  (ite (and (<= done x) (< x (+ done n))) (p x) (mem (+ d x))))
(assert (and {assumptions}))
(assert (not {claim}))
(check-sat)
"""))


# k is the quotient of delta-1 by stride, with remainder in [0,stride).
# The last ordinary body produces the live-out registers and any final trap.
bounds = """
(<= 1 stride 128) (<= stride cost 138) (<= 1 delta 4294967295)
(<= 0 k) (= bytes (* k stride)) (<= 0 (- delta 1 bytes)) (< (- delta 1 bytes) stride)
"""
check("prefix and final exit", bounds, "(and (< bytes delta) (<= delta (+ bytes stride)))")
check("scalar progress", bounds + "(<= 0 i) (< i k)",
      "(and (= (+ (* i stride) stride) (* (+ i 1) stride)) (<= (* (+ i 1) stride) bytes))")
check("charge range", bounds,
      "(and (<= bytes (* k cost)) (< (* k cost) 18446744073709551616))")
check("scalar fuel induction", "(<= 0 i) (<= 0 cost)",
      "(= (- fuel (* (+ i 1) cost)) (- fuel (* i cost) cost))")
# fuel here is the total prefix charge. The initial block charge already
# paid at loop entry serves as the block charge of the final ordinary body.
charge = "(<= 0 done) (< done bytes) (<= bytes fuel) (<= 1 n) (<= (+ done n) bytes)"
check("copy fuel induction", charge,
      "(and (<= n (- fuel (- fuel bytes) done)) (= (- fuel (- fuel bytes) done n) (- bytes (+ done n))))")
check("copy fuel exit", "(<= 0 bytes fuel)", "(= (+ (- fuel bytes) bytes) fuel)")

# Each copy writes P at its new points and preserves everything else.
# Coordinates are relative to d. Negative coordinates cover the seed.
step = "(<= 0 done) (< done bytes) (<= 1 n) (<= (+ done n) bytes)"
check("empty prefix", "(= done 0) (<= 0 i)", "(>= i done)")
check("extend prefix", step + " (<= 0 i) (< i (+ done n)) (=> (< i done) (= (mem (+ d i)) (p i)))",
      "(= (updated i) (p i))")
check("frame", step + " (or (< i 0) (>= i (+ done n)))", "(= (updated i) (mem (+ d i)))")

# Different allocations can be placed in disjoint integer intervals.
# With a lower destination, earlier stores also miss all future reads.
lane = step + " (<= 0 i) (< i n)"
ordinary = lane + " (or (<= (+ d n) s) (<= (+ s bytes) d))"
check("unmodified reads", ordinary,
      "(or (< (+ s done i) d) (>= (+ s done i) (+ d done)))")
check("single move snapshot", "(<= 0 i) (< i bytes) (= (p i) (old (+ s i)))",
      "(= (old (+ s (- (+ d i) d))) (p i))")

# At offset j the current source is either in the seed or in the
# already written prefix. Both give P(j) by the one-gap recurrence.
def source_at(j):
    return f"""
(= d (+ s gap)) (<= 1 gap)
(=> (< {j} gap) (= (mem (+ s {j})) (p {j})))
(=> (and (>= {j} gap) (< (- {j} gap) done))
    (= (mem (+ d (- {j} gap))) (p (- {j} gap))))
(=> (>= {j} gap) (= (p (- {j} gap)) (p {j})))
"""


check("scalar forward read", lane + " (<= n gap)" + source_at("(+ done i)"),
      "(= (mem (+ s done i)) (p (+ done i)))")
doubling = """
(<= 0 done) (< done bytes) (<= 1 gap) (= d (+ s gap))
(= n (ite (< (- bytes done) shift) (- bytes done) shift))
"""
check("disjoint and decreasing", doubling,
      "(and (<= 1 n) (<= (+ done n) bytes) (<= (+ s n) (+ d done)) (< (- bytes done n) (- bytes done)))")
# For a full chunk, done' = done + shift. P(done+i) = P(i) is initially
# reflexive. Its next instance uses this identity twice and one gap.
check("period base", "(= done 0)", "(= (p (+ done i)) (p i))")
check("period induction", doubling + """
(< (+ done n) bytes) (<= 0 i) (< (+ done n i) bytes)
(= (p (+ done i)) (p i))
(= (p (+ done done i)) (p (+ done i)))
(= (p (+ gap done done i)) (p (+ done done i)))
""", "(= (p (+ done n i)) (p i))")
read = doubling + source_at("i") + "(<= 0 i) (< i n) (= (p (+ done i)) (p i))"
check("doubling forward read", read, "(= (mem (+ s i)) (p (+ done i)))")
check("mutated source", read, "(= (mem (+ s i 1)) (p (+ done i)))", "sat")
check("mutated charge", charge, "(= (+ (- fuel bytes) bytes 1) fuel)", "sat")

run = subprocess.run([sys.argv[1], "-in"], input="".join(q for _, _, q in queries),
                     text=True, capture_output=True, check=True)
for (name, expected, _), actual in zip(queries, run.stdout.splitlines(), strict=True):
    if actual != expected:
        raise SystemExit(f"{name}: expected {expected}, got {actual}")
print(f"copy prefix: {len(queries)-2} obligations verified, 2 negative controls")
