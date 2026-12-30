"""Validate one iteration of the actual guest IR against the byte scan recurrence."""
from pathlib import Path
import re
import subprocess
import sys


def prove(name, body, expected):
    length = name in ("strlen", "strnlen")
    compare = name in ("strcmp", "strncmp", "memcmp", "bcmp")
    bounded = name in ("strnlen", "strncmp", "memcmp", "bcmp", "memchr")
    stop_zero = name in ("strcmp", "strncmp", "strchr")
    blocks = {}
    for line in map(str.strip, body.splitlines()):
        if line.endswith(":"):
            label = line[:-1]
            assert label not in blocks
            blocks[label] = []
        else:
            blocks[label].append(line)
    entry = [] if length or compare else ["%key = trunc i32 %c to i8"]
    assert blocks["entry"] == entry + ["br label %loop"]
    assert blocks["loop"].pop(0) == "%i = phi i64 [ 0, %entry ], [ %next, %step ]"
    assert blocks["step"] == ["%next = add i64 %i, 1", "br label %loop"]
    # The symbolic byte at each stream's current offset is unconstrained.
    # Reject all modifications of the load addresses or the recurrence.
    fixed = {
        "%p = getelementptr i8, ptr %a, i64 %i": "p",
        "%q = getelementptr i8, ptr %b, i64 %i": "q",
        "%x = load i8, ptr %p": "x",
        "%y = load i8, ptr %q": "y",
        "%l = zext i8 %x to i32": "l",
        "%r = zext i8 %y to i32": "r",
        "%d = sub i32 %l, %r": "d",
    }
    returns = {"ret ptr %p": "hit", "ret ptr null": "miss", "ret i64 %i": "len",
               "ret i32 %d": "diff", "ret i32 0": "equal"}
    # Encode results as tags. The exact instructions above determine the
    # payload, including the unsigned operands of the signed difference.
    tags = ["next", "hit", "miss", "len", "diff", "equal"]
    def tag(kind):
        return f"(_ bv{tags.index(kind)} 3)"

    def evaluate(label, seen, values, reads):
        assert label not in seen and len(seen) < 10
        if label == "step":
            return tag("next"), reads
        values = values.copy()
        for line in blocks[label][:-1]:
            if line in fixed:
                reg = fixed[line]
                assert reg not in values
                values[reg] = reg
                if reg in ("x", "y"):
                    reads += reg
            else:
                match = re.fullmatch(r"%(\w+) = icmp (eq|ne) i(8|64) %(\w+), (%\w+|0)", line)
                assert match, line
                reg, op, width, a, b = match.groups()
                right = values[b[1:]] if b != "0" else f"(_ bv0 {width})"
                values[reg] = f"({'=' if op == 'eq' else 'distinct'} {values[a]} {right})"
        end = blocks[label][-1]
        if end in returns:
            return tag(returns[end]), reads
        if end.startswith("br label %"):
            return evaluate(end[10:], seen | {label}, values, reads)
        cond, yes, no = re.fullmatch(r"br i1 %(\w+), label %(\w+), label %(\w+)", end).groups()
        branches = [evaluate(edge, seen | {label}, values, reads) for edge in (yes, no)]
        return tuple(f"(ite {values[cond]} {a} {b})" for a, b in zip(*branches))

    # LLVM assembly is independently checked by llvm-as, including dominance.
    actual, reads = evaluate("loop", set(), {"i":"i", "n":"n", "key":"key"}, "none")
    miss = tag("len" if length else "equal" if compare else "miss")
    otherwise = f"(ite (= x #x00) {miss} {tag('next')})" if stop_zero else tag("next")
    pred = "(distinct x y)" if compare else "(= x #x00)" if length else "(= x key)"
    success = tag("diff" if compare else "len" if length else "hit")
    spec = f"(ite {pred} {success} {otherwise})"
    required = "nonexy" if compare else "nonex"
    if bounded:
        spec = f"(ite (= i n) {miss} {spec})"
        required = f"(ite (= i n) none {required})"
    query = f"""(set-logic QF_BV)
(declare-const i (_ BitVec 64))
(declare-const n (_ BitVec 64))
(declare-const x (_ BitVec 8))
(declare-const y (_ BitVec 8))
(declare-const key (_ BitVec 8))
(define-fun none () (_ BitVec 2) #b00)
(define-fun nonex () (_ BitVec 2) #b01)
(define-fun nonexy () (_ BitVec 2) #b10)
(assert (or (distinct {actual} {spec}) (distinct {reads} {required})))
(check-sat)"""
    answer = subprocess.run([sys.argv[1], "-in"], input=query, text=True,
                            capture_output=True, check=True, timeout=20).stdout.strip()
    if answer != expected:
        raise ValueError(f"{name}: expected {expected}, got {answer}")


if not __debug__:
    raise SystemExit("assertions required")
ir = Path("src/libc.ll").read_text()
subprocess.run(["llvm-as", "src/libc.ll", "-o", "/dev/null"], check=True)
for name in ("strlen", "strnlen", "strcmp", "strncmp", "memcmp", "bcmp", "memchr", "strchr"):
    body, = re.findall(rf"^define \w+ @{name}\([^\n]+\) \{{\n(.*?)\n\}}", ir, re.M | re.S)
    prove(name, body, "unsat")
    flipped = re.sub(r"icmp (ne|eq)", lambda m: "icmp eq" if m[1]=="ne" else "icmp ne", body, count=1)
    prove(name, flipped, "sat")


def check_last(body, expected):
    # Extract the two predicates and select operands. Pin the load, loop
    # state and return to the checked recurrence, including the zero byte.
    pattern = r"""entry:
  %key = trunc i32 %c to i8
  br label %loop
loop:
  %i = phi i64 \[ 0, %entry \], \[ %next, %step \]
  %last = phi ptr \[ null, %entry \], \[ %best, %step \]
  %p = getelementptr i8, ptr %a, i64 %i
  %x = load i8, ptr %p
  %hit = icmp (eq|ne) i8 %x, %key
  %best = select i1 %hit, ptr %(p|last), ptr %(p|last)
  %zero = icmp (eq|ne) i8 %x, 0
  br i1 %zero, label %done, label %step
step:
  %next = add i64 %i, 1
  br label %loop
done:
  ret ptr %best"""
    match = re.fullmatch(pattern, body)
    if not match:
        raise ValueError("review the strrchr loop")
    hit, yes, no, zero = match.groups()
    op = {"eq": "=", "ne": "distinct"}
    query = f"""(set-logic QF_BV)
(declare-const x (_ BitVec 8))
(declare-const c (_ BitVec 32))
(declare-const p (_ BitVec 64))
(declare-const last (_ BitVec 64))
(define-fun key () (_ BitVec 8) ((_ extract 7 0) c))
(define-fun best () (_ BitVec 64) (ite ({op[hit]} x key) {yes} {no}))
(assert (or (distinct ({op[zero]} x #x00) (= x #x00))
            (distinct best (ite (distinct x key) last p))))
(check-sat)"""
    result = subprocess.check_output([sys.argv[1], "-in"], input=query, text=True, timeout=20)
    if result.strip() != expected:
        raise ValueError(f"strrchr: expected {expected}, got {result}")


last, = re.findall(r"^define ptr @strrchr\(ptr %a, i32 %c\) \{\n(.*?)\n\}", ir, re.M | re.S)
check_last(last, "unsat")
check_last(last.replace("%p, ptr %last", "%last, ptr %p"), "sat")
check_last(last.replace("%zero = icmp eq", "%zero = icmp ne"), "sat")

def check_copy(body, expected):
    # One step, assuming live disjoint ranges with room through the NUL.
    # Separate arrays represent source and destination under non-aliasing.
    pattern = r"""entry:
  br label %copy
copy:
  %i = phi i64 \[ 0, %entry \], \[ %next, %step \]
  %src = getelementptr i8, ptr %s, i64 %i
  %dst = getelementptr i8, ptr %d, i64 %i
  %c = load i8, ptr %src
  store i8 (%c|0), ptr %dst
  %done = icmp (eq|ne) i8 %c, 0
  br i1 %done, label %end, label %step
step:
  %next = add i64 %i, ([12])
  br label %copy
end:
  ret ptr %(d|s)"""
    match = re.fullmatch(pattern, body)
    if not match:
        raise ValueError("review the strcpy loop")
    payload, test, stride, result = match.groups()
    query = f"""(set-logic QF_AUFBV)
(define-sort Word () (_ BitVec 64))
(define-sort Bytes () (Array Word (_ BitVec 8)))
(declare-const before Bytes)
(declare-const src Bytes)
(declare-const i Word)
(declare-const j Word)
(declare-const d Word)
(declare-const s Word)
(assert (distinct s d))
(assert (bvult i #x0000000001000000))
(define-fun c () (_ BitVec 8) (select src i))
(define-fun after () Bytes (store before i {'c' if payload == '%c' else '#x00'}))
(define-fun done () Bool ({'=' if test == 'eq' else 'distinct'} c #x00))
(assert (or
    (distinct (select after j) (ite (= i j) (select src j) (select before j)))
    (distinct done (= c #x00))
    (and done (distinct {result} d))
    (and (not done) (distinct (bvadd i (_ bv{stride} 64)) (bvadd i (_ bv1 64))))))
(check-sat)"""
    answer = subprocess.check_output([sys.argv[1], "-in"], input=query, text=True, timeout=20)
    if answer.strip() != expected:
        raise ValueError(f"strcpy: expected {expected}, got {answer}")


copy, = re.findall(r"^define ptr @strcpy\(ptr %d, ptr %s\) \{\n(.*?)\n\}", ir, re.M | re.S)
check_copy(copy, "unsat")
for original, changed in [("store i8 %c", "store i8 0"), ("icmp eq", "icmp ne"),
                          ("%i, 1", "%i, 2"), ("ret ptr %d", "ret ptr %s")]:
    check_copy(copy.replace(original, changed), "sat")


def append_step(body):
    # Offsets are relative to disjoint, live input and output ranges.
    # n and m exclude the first NUL. The capacity includes the final NUL.
    pattern = r"""entry:
  br label %find
find:
  %p = phi ptr \[ %d, %entry \], \[ %next, %step \]
  %x = load i8, ptr %p
  %empty = icmp (eq|ne) i8 %x, 0
  br i1 %empty, label %copy, label %step
step:
  %next = getelementptr i8, ptr %p, i64 ([12])
  br label %find
copy:
  %i = phi i64 \[ ([01]), %find \], \[ %j, %advance \]
  %src = getelementptr i8, ptr %s, i64 %i
  %dst = getelementptr i8, ptr %(p|d), i64 %i
  %c = load i8, ptr %src
  store i8 (%c|0), ptr %dst
  %done = icmp (eq|ne) i8 %c, 0
  br i1 %done, label %end, label %advance
advance:
  %j = add i64 %i, ([12])
  br label %copy
end:
  ret ptr %(d|p)"""
    hit = re.fullmatch(pattern, body)
    if not hit:
        raise ValueError("review strcat search and copy loops")
    find, step, start, base, payload, stop, stride, result = hit.groups()
    op = {"eq": "=", "ne": "distinct"}
    # For any observation j the copy invariant supplies the byte before a
    # step. Advancing must extend that invariant by one byte, even at NUL.
    return f"""(set-logic QF_UFLIA)
(declare-const n Int)
(declare-const m Int)
(declare-const p Int)
(declare-const i Int)
(declare-const j Int)
(declare-const x Int)
(declare-const old Int)
(declare-fun src (Int) Int)
(define-fun c () Int (src i))
(assert (and (<= 0 p n) (<= 0 i m) (< (+ n m) 16777216)
             (<= 0 x 255) (<= 0 c 255) (= (= x 0) (= p n)) (= (= c 0) (= i m))))
(define-fun found () Bool ({op[find]} x 0))
(define-fun done () Bool ({op[stop]} c 0))
(define-fun at () Int (+ {'n' if base == 'p' else '0'} i))
(define-fun prefix ((count Int)) Int (ite (and (<= n j) (< j (+ n count))) (src (- j n)) old))
(define-fun after () Int (ite (= j at) {'c' if payload == '%c' else '0'} (prefix i)))
(assert (or (distinct found (= p n))
            (and (not found) (or (> (+ p {step}) n) (distinct (+ p {step}) (+ p 1))))
            (and found (or (distinct {start} 0) (distinct (prefix {start}) old)))
            (distinct at (+ n i))
            (distinct done (= i m))
            (and done (or (distinct {'0' if result == 'd' else 'n'} 0)
                          (distinct after (prefix (+ m 1)))))
            (and (not done) (or (not (<= 0 (+ i {stride}) m))
                                (distinct (+ i {stride}) (+ i 1))
                                (distinct after (prefix (+ i {stride})))))))
(check-sat)
(reset)
"""


append, = re.findall(r"^define ptr @strcat\(ptr %d, ptr %s\) \{\n(.*?)\n\}", ir, re.M | re.S)
tests = [append_step(append)]
for old, new in [
    ("%empty = icmp eq", "%empty = icmp ne"), ("ptr %p, i64 1", "ptr %p, i64 2"),
    ("[ 0, %find ]", "[ 1, %find ]"), ("ptr %p, i64 %i", "ptr %d, i64 %i"),
    ("store i8 %c", "store i8 0"), ("%done = icmp eq", "%done = icmp ne"),
    ("%j = add i64 %i, 1", "%j = add i64 %i, 2"), ("ret ptr %d", "ret ptr %p"),
]:
    tests.append(append_step(append.replace(old, new)))
answers = subprocess.check_output([sys.argv[1], "-in"], input="".join(tests), text=True, timeout=90)
if answers.split() != ["unsat"] + ["sat"] * 8:
    raise ValueError(f"review strcat transitions: {answers}")
print("strcat search, appended prefix through NUL and eight controls verified")


def check_duplicate(body, expected):
    # One step under the live input bound. Model the malloc result as an
    # arbitrary word and compare requests, copy length and null handling.
    pattern = r"""entry:
  br label %loop
loop:
  %i = phi i64 \[ 0, %entry \], \[ %next, %loop \]
  %p = getelementptr i8, ptr %a, i64 %i
  %x = load i8, ptr %p
  %next = add i64 %i, ([12])
  %zero = icmp (eq|ne) i8 %x, 0
  br i1 %zero, label %copy, label %loop
copy:
  %d = call ptr @malloc\(i64 %(next|i)\)
  %missing = icmp (eq|ne) ptr %d, null
  br i1 %missing, label %done, label %write
write:
  call void @llvm\.memcpy\.p0\.p0\.i64\(ptr %d, ptr %a, i64 %(next|i), i1 false\)
  br label %done
done:
  ret ptr %d"""
    match = re.fullmatch(pattern, body)
    if not match:
        raise ValueError("review the strdup loop")
    stride, test, request, null_test, amount = match.groups()
    op = {"eq": "=", "ne": "distinct"}
    query = f"""(set-logic QF_BV)
(define-sort Word () (_ BitVec 64))
(declare-const x (_ BitVec 8))
(declare-const i Word)
(declare-const d Word)
(assert (bvult i #x0000000001000000))
(define-fun next () Word (bvadd i (_ bv{stride} 64)))
(define-fun size () Word (bvadd i (_ bv1 64)))
(define-fun done () Bool ({op[test]} x #x00))
(define-fun missing () Bool ({op[null_test]} d (_ bv0 64)))
(assert (or
    (distinct done (= x #x00))
    (and (not done) (distinct next size))
    (and done (distinct {request} size))
    (and done (distinct missing (= d (_ bv0 64))))
    (and done (not missing) (distinct {amount} size))))
(check-sat)"""
    answer = subprocess.check_output([sys.argv[1], "-in"], input=query, text=True, timeout=20)
    if answer.strip() != expected:
        raise ValueError(f"strdup: expected {expected}, got {answer}")


duplicate, = re.findall(r"^define ptr @strdup\(ptr %a\) \{\n(.*?)\n\}", ir, re.M | re.S)
check_duplicate(duplicate, "unsat")
for original, changed in [("%i, 1", "%i, 2"), ("icmp eq i8", "icmp ne i8"),
                          ("malloc(i64 %next)", "malloc(i64 %i)"),
                          ("icmp eq ptr", "icmp ne ptr"), ("%next, i1", "%i, i1")]:
    check_duplicate(duplicate.replace(original, changed), "sat")
print("9 guest byte scans, strcpy and strdup transitions and negative controls verified")


def check_reject_span(body, expected):
    # Pin both load addresses, all branch destinations, PHIs and the return.
    # Compare the state after one nested iteration with a first-match scan.
    pattern = r"""entry:
  br label %outer
outer:
  %i = phi i64 \[ 0, %entry \], \[ %next, %step \]
  %p = getelementptr i8, ptr %a, i64 %i
  %x = load i8, ptr %p
  %end = icmp (eq|ne) i8 %x, 0
  br i1 %end, label %done, label %inner
inner:
  %j = phi i64 \[ 0, %outer \], \[ %more, %advance \]
  %q = getelementptr i8, ptr %reject, i64 %j
  %y = load i8, ptr %q
  %hit = icmp (eq|ne) i8 %x, %y
  br i1 %hit, label %done, label %advance
advance:
  %more = add i64 %j, ([12])
  %last = icmp (eq|ne) i8 %y, 0
  br i1 %last, label %step, label %inner
step:
  %next = add i64 %i, ([12])
  br label %outer
done:
  ret i64 %i"""
    match = re.fullmatch(pattern, body)
    if not match:
        raise ValueError("review the strcspn loop")
    end, hit, more, last, step = match.groups()
    op = {"eq": "=", "ne": "distinct"}
    query = f"""(set-logic QF_BV)
(declare-const i (_ BitVec 64))
(declare-const j (_ BitVec 64))
(declare-const x (_ BitVec 8))
(declare-const y (_ BitVec 8))
(assert (bvult i #x0000000001000000))
(assert (bvult j #x0000000001000000))
(define-fun end () Bool ({op[end]} x #x00))
(define-fun hit () Bool ({op[hit]} x y))
(define-fun last () Bool ({op[last]} y #x00))
(define-fun stop () Bool (or end hit))
(define-fun advance () Bool (and (not stop) last))
(assert (or (distinct (not end) (distinct x #x00))
            (distinct stop (or (= x #x00) (= x y)))
            (distinct advance (and (distinct x #x00) (= y #x00)))
            (and advance (distinct (bvadd i (_ bv{step} 64)) (bvadd i (_ bv1 64))))
            (and (not stop) (not last)
                 (distinct (bvadd j (_ bv{more} 64)) (bvadd j (_ bv1 64))))))
(check-sat)"""
    answer = subprocess.check_output([sys.argv[1], "-in"], input=query, text=True, timeout=20)
    if answer.strip() != expected:
        raise ValueError(f"strcspn: expected {expected}, got {answer}")


span, = re.findall(r"^define i64 @strcspn\(ptr %a, ptr %reject\) \{\n(.*?)\n\}", ir, re.M | re.S)
check_reject_span(span, "unsat")
for key in ("%end = icmp eq", "%hit = icmp eq", "%last = icmp eq", "%i, 1", "%j, 1"):
    check_reject_span(span.replace(key, key.replace("eq", "ne").replace("1", "2")), "sat")
print("strcspn nested scan transition and five controls verified")
