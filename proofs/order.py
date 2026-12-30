"""Inductive progress and index checks for the guest array algorithms."""
from pathlib import Path
import re
import subprocess
import sys


def statement(program, name):
    matches = re.findall(rf"^  %{name} = (.+)$", program, re.M)
    if len(matches) != 1:
        raise ValueError(name)
    return matches[0]


def expression(text):
    # These expressions use natural indices. For the signed comparisons,
    # order is the mathematical signed i32 comparator result.
    words = text.replace(",", "").replace("%", "").split()
    if words[:2] == ["select", "i1"] and words[3::2] == ["i64", "i64"]:
        return "Int", f"(ite {words[2]} {words[4]} {words[6]})"
    if words[0] == "icmp" and words[2] in ("i32", "i64"):
        op = {"slt": "<", "ult": "<", "uge": ">=", "eq": "=", "ne": "distinct"}[words[1]]
        return "Bool", f"({op} {words[3]} {words[4]})"
    op, ty, x, y = words
    if ty != "i64":
        raise ValueError(text)
    if op in ("lshr", "shl"):
        y = 2 ** int(y)
    token = {"lshr": "div", "shl": "*", "add": "+", "sub": "-"}[op]
    return "Int", f"({token} {x} {y})"


def obligation(source, inputs, names, pre, post):
    lines = [f"(declare-const {v} Int)" for v in inputs.split()]
    for name in names.split():
        rhs = statement(source, name)
        kind, body = expression(rhs)
        lines.append(f"(define-fun {name} () {kind} {body})")
    # Prove the domain is inhabited before checking the counterexample.
    lines += [f"(assert (and {pre}))", "(check-sat)", f"(assert (not (and {post})))", "(check-sat)"]
    return "\n".join(lines)


def search(src):
    return obligation(src, "lo hi n order k", "sum mid lower after nextlo nexthi",
        """(<= 0 lo k) (< k hi) (<= hi n 16777216) (distinct order 0)
        (ite (< order 0) (< k (div (+ lo hi) 2)) (> k (div (+ lo hi) 2)))""",
        """(<= lo mid) (< mid hi) (<= sum 33554432)
        (<= lo nextlo k) (< k nexthi) (<= nexthi hi)
        (< (- nexthi nextlo) (- hi lo))""")


def shrink(src):
    return obligation(src, "lo hi n order", "sum mid lower after nextlo nexthi",
        "(<= 0 lo) (< lo hi) (<= hi n 16777216) (distinct order 0)",
        """(<= lo mid) (< mid hi) (<= sum 33554432)
        (<= lo nextlo nexthi hi) (< (- nexthi nextlo) (- hi lo))""")


def outer(src):
    return obligation(src, "first length n", "half build pred last start end",
        "(<= 2 length n 16777216) (<= 0 first (div length 2))",
        """(<= 1 half) (< half n) (<= 0 start) (< start end)
        (<= end length) (< (+ start end) (+ first length))
        (ite build (and (= end length) (= (+ start 1) first))
                   (and (= start 0) (= end last) (= (+ last 1) length)))""")


def sift(src):
    return obligation(src, "root end order", "twice left leaf right pair less best",
        "(<= 0 root) (< root end) (<= end 16777216)",
        """(<= right 33554432) (= leaf (>= (+ (* root 2) 1) end))
        (=> (not leaf) (and (< root left end) (= right (+ left 1))
            (= pair (< right end))
            (=> pair (and (< root best end) (= best (ite (< order 0) right left))))))""")


def swap(src):
    return obligation(src, "i width", "j more", "(<= 0 i) (< i width) (<= width 16777216)",
        "(= j (+ i 1)) (<= j width) (= more (< j width))")


def exchange(src):
    # Translate the actual straight-line body. Require an exact loop
    # boundary, memory width and operation sequence, including load order.
    code = src.split("\nswap:\n")[1].split("\nfinish:")[0].strip().splitlines()
    if (code[0] != "%i = phi i64 [ 0, %exchange ], [ %j, %swap ]" or
            code[-1].strip() != "br i1 %more, label %swap, label %sift" or len(code) != 10):
        raise ValueError(code)
    lines = ["""
(define-sort Mem () (Array Int Int))
(declare-const original Mem)
(declare-const m0 Mem)
(declare-const a Int)
(declare-const b Int)
(declare-const width Int)
(declare-const i Int)
(declare-const k Int)
(define-fun expected ((n Int) (x Int)) Int
 (ite (and (<= a x) (< x (+ a n))) (select original (+ b (- x a)))
 (ite (and (<= b x) (< x (+ b n))) (select original (+ a (- x b)))
 (select original x))))
(assert (and (<= 0 a) (<= 0 b) (<= 0 i) (< i width)
             (or (<= (+ a width) b) (<= (+ b width) a))))
"""]
    for row in code[1:3]:
        name, base, index = re.fullmatch(
            r"  %(\w+) = getelementptr i8, ptr %(\w+), i64 %(\w+)", row).groups()
        lines.append(f"(define-fun {name} () Int (+ {base} {index}))")
    for row in code[3:5]:
        name, ptr = re.fullmatch(r"  %(\w+) = load i8, ptr %(\w+)", row).groups()
        lines.append(f"(define-fun {name} () Int (select m0 {ptr}))")
    for idx, row in enumerate(code[5:7]):
        val, ptr = re.fullmatch(r"  store i8 %(\w+), ptr %(\w+)", row).groups()
        lines.append(f"(define-fun m{idx+1} () Mem (store m{idx} {ptr} {val}))")
    _, successor = expression(statement(src, "j"))
    lines.append(f"""
(define-fun j () Int {successor})
(assert (= (select m0 k) (expected i k)))
(assert (= (select m0 ap) (expected i ap)))
(assert (= (select m0 bp) (expected i bp)))
(check-sat)
(assert (or (not (= (expected 0 k) (select original k)))
            (not (= (select m2 k) (expected j k)))))
(check-sat)
""")
    return "\n".join(lines)


def run(z3, query, expected):
    output = subprocess.check_output([z3, "-in"], input=query, text=True, timeout=30)
    if output.split() != ["sat", expected]:
        raise ValueError((query, output))


if __name__ == "__main__":
    binary, heap = Path("src/libc-order.ll").read_text().split("define void @qsort")
    for proof, text, old, new in [
        (search, binary, "slt i32", "eq i32"),
        (shrink, binary, "add i64 %mid, 1", "add i64 %mid, 0"),
        (outer, heap, "sub i64 %first, 1", "sub i64 %first, 0"),
        (sift, heap, "add i64 %twice, 1", "add i64 %twice, 0"),
        (exchange, heap, "store i8 %x, ptr %bp", "store i8 %y, ptr %bp"),
        (swap, heap, "add i64 %i, 1", "add i64 %i, 2"),
    ]:
        run(sys.argv[1], proof(text), "unsat")
        run(sys.argv[1], proof(text.replace(old, new)), "sat")
    print("Search interval and heap progress checks passed with six negative controls")
