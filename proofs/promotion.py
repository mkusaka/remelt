"""Compare the private-slot byte map to the interval model for each prior field."""
from pathlib import Path
import re
import subprocess
import sys


def capture(text, pattern):
    hits = re.findall(pattern, text)
    if len(hits) != 1:
        raise ValueError(f"review promotion guard: {pattern}")
    return hits[0]


def mismatch(text):
    # Keep the actual comparisons and connective of each guard independent.
    op1, join, op2 = capture(text, r"^start(!=|==)loc\.offset(\|\||&&)width(!=|==)w$")
    cmp = {"!=": "distinct", "==": "="}
    connect = {"||": "or", "&&": "and"}
    return f"({connect[join]} ({cmp[op1]} start offset) ({cmp[op2]} width w))"


def extract(source):
    code = "".join(re.sub(r"//[^\n]*", "", source).split())
    maximum = capture(code, r"Alloca\(d,n\)if\(1\.\.=(\d+)\)\.contains\(&n\)=>")
    gep = capture(code, r"ifoff(>=|>)loc\.sizeasu64\{continue'function;\}"
                  r"slots\[d\]=Some\(Location\{offset:offasu32,\.\.loc\}\);")
    unit, relation = capture(code, r"letend=self\.offset\.checked_add\(width\.div_ceil\((\d+)\)\)\?;"
                            r"\(endasusize(<=|<)self\.size\)\.then_some\(self\.offset\.\.end\)")
    direct = capture(code, r"ifp==loc\.root&&w\.div_ceil\((\d+)\)asusize!=loc\.size")
    store = capture(code, r"bytes\.insert\(\(loc\.root,at\),\(loc\.offset,w,v\)\)&&\(([^()]+)\)")
    load = capture(code, r"bytes\.get\(&\(loc\.root,loc\.offset\)\)else\{continue'function;\};if([^{}]+)\{")
    expected = """
        Store(w, v, Reg(p)) if !escapes(v) => {
            let Some(loc) = slots[p] else { continue 'function; };
            if p == loc.root && w.div_ceil(DIRECT) as usize != loc.size { continue 'function; }
            let Some(window) = loc.window(w) else { continue 'function; };
            for at in window {
                if let Some((start,width,_)) = bytes.insert((loc.root,at),(loc.offset,w,v))
                    && (STORE) { continue 'function; }
            }
            rewrites.push((i,Nop));
        }
        Load(d,w,Reg(p)) => {
            let Some(loc) = slots[p] else { continue 'function; };
            let Some(&(start,width,v)) = bytes.get(&(loc.root,loc.offset)) else { continue 'function; };
            if LOAD { continue 'function; }
            rewrites.push((i,Select(d,Imm(1),v,v)));
        }"""
    if code.count("".join(expected.split()).replace("DIRECT", direct)
                  .replace("STORE", store).replace("LOAD", load)) != 1:
        raise ValueError("review promotion map update or load forwarding")
    if not (1 <= int(unit) <= 64 and 1 <= int(direct) <= 64):
        raise ValueError("review byte units")
    return int(maximum), gep, int(unit), relation, int(direct), mismatch(store), mismatch(load)


def model(maximum, gep, unit, relation, direct, store, load):
    # At most eight iterations on the admitted bit widths. Compare every
    # byte against one arbitrary existing field, including a distinct root.
    visits = " ".join(f"(and (< {j} count) (owned (+ offset {j})))" for j in range(8))
    return f"""(set-logic QF_LIA)
(declare-const candidate Int)
(declare-const signed Int)
(declare-const present Bool)
(declare-const size Int)
(declare-const offset Int)
(declare-const start Int)
(declare-const width Int)
(declare-const w Int)
(declare-const root Int)
(declare-const other Int)
(declare-const direct Bool)
(declare-const lane Int)
(assert (and (>= candidate 0) (<= (- 2147483648) signed 2147483647)))
(define-fun off () Int (ite (< signed 0) (+ signed 4294967296) signed))
(assert (and (<= 1 size 4096) (<= 0 offset size) (<= 0 start 4096)
             (<= 1 width 64) (<= 1 w 64) (=> direct (= offset 0))))
(define-fun bytes ((bits Int)) Int (+ 1 (div (- bits 1) 8)))
(define-fun end () Int (+ start (bytes width)))
(assert (<= end (ite (= root other) size 4096)))
(define-fun count () Int (div (+ w {unit-1}) {unit}))
(define-fun limit () Int (+ offset count))
(define-fun fits () Bool (and (<= size {maximum}) (<= limit 4294967295) ({relation} limit size)))
(define-fun full () Bool (or (not direct) (= size (div (+ w {direct-1}) {direct}))))
(define-fun owned ((at Int)) Bool (and present (= root other) (<= start at) (< at end)))
(define-fun visited () Bool (or {visits}))
(define-fun conflict () Bool (and visited {store}))
(define-fun forward () Bool (and (owned offset) (not {load})))
(define-fun identical () Bool (and present (= root other) (= start offset) (= width w)))
(define-fun overlap () Bool (and present (= root other) (< offset end) (< start (+ offset (bytes w)))))
(assert (or
  (distinct (<= 1 candidate {maximum}) (<= 1 candidate 4096))
  (distinct (not ({gep} off size)) (<= 0 signed size))
  (distinct count (bytes w))
  (distinct fits (<= (+ offset (bytes w)) size))
  (distinct full (or (not direct) (= size (bytes w))))
  (and fits (distinct visited overlap))
  (and fits full (distinct conflict (and overlap (not identical))))
  (distinct forward identical)
  (and forward (or (not fits) (and (<= 0 lane) (< lane count) (not (owned (+ offset lane))))))))
"""


if __name__ == "__main__":
    source = Path("src/opt.rs").read_text()
    query = model(*extract(source))
    tests = [query]
    for before, after in [
        ("1..=4096", "1..=4097"),
        ("off > loc.size as u64", "off >= loc.size as u64"),
        ("width.div_ceil(8)", "width.div_ceil(16)"),
        ("end as usize <= self.size", "end as usize < self.size"),
        ("w.div_ceil(8) as usize", "w.div_ceil(4) as usize"),
        ("(start != loc.offset || width != w)", "(start != loc.offset && width != w)"),
        ("if start != loc.offset || width != w", "if start != loc.offset && width != w"),
    ]:
        tests.append(model(*extract(source.replace(before, after))))
    tests.append(query.replace("(= root other) (<= start at)", "true (<= start at)"))
    tests.append(query.replace("(< 1 count)", "false"))
    script = "".join(q + "\n(check-sat)\n(reset)\n" for q in tests)
    answers = subprocess.check_output([sys.argv[1], "-in"], input=script, text=True, timeout=120)
    if answers.split() != ["unsat"] + ["sat"] * (len(tests) - 1):
        raise ValueError(f"review promotion byte map: {answers}")
    print("Private field admission, byte overlap and forwarding verified with nine controls")
