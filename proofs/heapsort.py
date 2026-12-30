"""Inductive array model for the two phases of the guest heap sort."""
import subprocess
import sys


PRELUDE = """
(define-sort Data () (Array Int Int))
(declare-const a Data)
(declare-const n Int)
(declare-const h Int)
(declare-const s Int)
(declare-const r Int)
(declare-const i Int)
(declare-const j Int)
(declare-const v Int)
(define-fun p ((x Int)) Int (div (- x 1) 2))
(define-fun l ((x Int)) Int (+ (* 2 x) 1))
(define-fun child ((x Int) (y Int)) Bool (and (< 0 y h) (= x (p y))))
(define-fun edge ((b Data) (x Int)) Bool (>= (select b (p x)) (select b x)))
(define-fun ordered ((b Data) (k Int) (x Int) (y Int)) Bool
  (=> (and (<= 0 x) (< x y n) (<= k y)) (<= (select b x) (select b y))))
(define-fun swap ((x Int) (y Int)) Data (store (store a x (select a y)) y (select a x)))
(define-fun inv ((b Data) (root Int) (x Int)) Bool
  (and (=> (and (< 0 x h) (<= s (p x)) (distinct (p x) root)) (edge b x))
       (=> (and (child root x) (<= s (p root))) (>= (select b (p root)) (select b x)))))
(define-fun left () Int (l r))
(define-fun right () Int (+ 1 left))
(define-fun c () Int (ite (and (< right h) (< (select a left) (select a right))) right left))
(define-fun b () Data (swap r c))
(define-fun last () Int (- h 1))
(define-fun e () Data (swap 0 last))
(define-fun occ ((x Int)) Int (ite (= x v) 1 0))
(assert (<= 1 h n))
"""
SIFT = """
(<= 0 s r) (< r h) (inv a r i) (inv a r r) (inv a r c)
(inv a r left) (inv a r right)
"""
SWAP = SIFT + """
(< left h) (< (select a r) (select a c))
"""
# Each input invariant may be instantiated at any index. Negate its
# preservation at an arbitrary index i, avoiding solver quantifier heuristics.
CASES = {
    "initial leaves": ("true", "(=> (< 0 i h) (< (p i) (div h 2)))"),
    "build step": ("""(<= 0 s) (< s (div h 2))
        (=> (and (< 0 i h) (< s (p i))) (edge a i))""", "(inv a s i)"),
    "sift advances": (SWAP, "(and (< r c h) (inv b c i))"),
    "sift preserves suffix": (SWAP + """
        (ordered a h i j) (ordered a h r j) (ordered a h c j)""",
        "(ordered b h i j)"),
    "sift completes": (SIFT + """
        (or (>= left h) (>= (select a r) (select a c)))""",
        "(=> (and (< 0 i h) (<= s (p i))) (edge a i))"),
    "maximum base": ("true", "(>= (select a 0) (select a 0))"),
    "maximum induction": ("""(< 0 i h) (edge a i)
        (>= (select a 0) (select a (p i)))""",
        "(and (<= 0 (p i)) (< (p i) i) (>= (select a 0) (select a i)))"),
    "extract starts sift": ("""(>= h 2) (=> (< 0 i h) (edge a i))""",
        "(=> (and (< 0 i last) (distinct (p i) 0)) (edge e i))"),
    "extract grows suffix": ("""(>= h 2)
        (ordered a h i j) (ordered a h 0 j) (ordered a h last j)
        (=> (<= 0 i last) (>= (select a 0) (select a i)))
        (>= (select a 0) (select a last))""",
        "(ordered e last i j)"),
    "singleton finishes": ("(= h 1) (ordered a h i j) (<= 0 i) (< i j n)",
                           "(<= (select a i) (select a j))"),
    "swap multiplicities": ("""(<= 0 r) (< r j n)""",
        """(and (= (+ (occ (select a r)) (occ (select a j)))
                  (+ (occ (select (swap r j) r)) (occ (select (swap r j) j))))
             (=> (distinct i r j) (= (select (swap r j) i) (select a i))))"""),
}


def check(solver, model, name, expected):
    pre, post = CASES[name]
    query = model + f"""
(assert (and {pre}))
(check-sat)
(assert (not {post}))
(check-sat)
"""
    result = subprocess.check_output([solver, "-in"], input=query, text=True, timeout=30)
    if result.split() != ["sat", expected]:
        raise ValueError((name, result))


if __name__ == "__main__":
    for key in CASES:
        check(sys.argv[1], PRELUDE, key, "unsat")
    for name, old, new in [
        ("sift completes", "(< (select a left)", "(> (select a left)"),
        ("extract grows suffix", "(swap 0 last)", "a"),
        ("swap multiplicities", "(select a y)", "(select a x)"),
    ]:
        check(sys.argv[1], PRELUDE.replace(old, new), name, "sat")
    print(f"Heap model: {len(CASES)} inductive checks and three negative controls passed")
