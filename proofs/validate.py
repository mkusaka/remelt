"""Check concrete Remelt translations by comparing LLVM bit-vector semantics.

Only accept closed integer graphs with checked termination. Use LLVM to verify and print
the input, then independently read the optimized rustc output for a public
fixed entry. No Python eval and no user-provided names in generated code.
"""

import argparse
from collections import defaultdict
from dataclasses import dataclass
from graphlib import TopologicalSorter
from pathlib import Path
import re
import subprocess
import tempfile


def require(ok, detail):
    if not ok:
        raise ValueError(detail)


def match(pattern, text):
    result = re.fullmatch(pattern, text)
    require(result, f"unsupported LLVM syntax: {text[:180]}")
    return result.groups()


def bv(number, width):
    return f"(_ bv{number % (1 << width)} {width})"


def extend(expr, count, signed=False):
    op = "sign" if signed else "zero"
    return f"((_ {op}_extend {count}) {expr})" if count else expr


def low(expr, width):
    return f"((_ extract {width-1} 0) {expr})"


def conjunction(*terms):
    parts = [term for term in terms if term != "true"]
    return "(and " + " ".join(parts) + ")" if parts else "true"


@dataclass(frozen=True)
class Word:
    width: int
    bits: str
    valid: str = "true"

    def test(self):
        require(self.width == 1, "expected i1")
        return f"(= {self.bits} #b1)"


# The source may have narrow parameters. Quantify over the *whole* caller
# word and truncate it only in the native semantics. Upper-bit errors in the
# generated entry are therefore visible to the solver.
class Formula:
    def __init__(self):
        self.lines = ["(set-logic QF_BV)", "(set-option :timeout 30000)"]

    def bind(self, expr, width=None):
        name = f"t{len(self.lines)}"
        ty = f"(_ BitVec {width})" if width else "Bool"
        self.lines.append(f"(define-fun {name} () {ty} {expr})")
        return name

    def word(self, width, expr, *valid):
        require(1 <= width <= 128, "unsupported width")
        return Word(width, self.bind(expr, width), self.bind(conjunction(*valid)))


NAME = r"[-a-zA-Z$._0-9]+"
VALUE = rf"(?:%{NAME}|-?\d+|false|true|poison)"
TYPE = r"i(\d+)"
OP = r"(add|sub|mul|and|or|xor|shl|lshr|ashr|udiv|urem|sdiv|srem)"
FLAGS = r"((?:(?:nuw|nsw|exact|disjoint|nneg) )*)"


def binary(formula, op, flags, left, right):
    w, a, b = left.width, left.bits, right.bits
    bits = f"(bv{op} {a} {b})"
    valid = [left.valid, right.valid]
    if op in ("shl", "lshr", "ashr"):
        valid.append(f"(bvult {b} {bv(w, w)})")
    if op in ("shl", "add", "sub", "mul"):
        for flag in flags:
            require(flag in ("nsw", "nuw"), flag)
            sign = flag == "nsw"
            wide = f"(bv{op} {extend(a, w, sign)} {extend(b, w, sign)})"
            valid.append(f"(= {wide} {extend(bits, w, sign)})")
    elif op == "or" and flags == ["disjoint"]:
        valid.append(f"(= (bvand {a} {b}) {bv(0, w)})")
    elif flags == ["exact"] and op in ("lshr", "ashr"):
        valid.append(f"(= (bvshl {bits} {b}) {a})")
    elif flags == ["exact"] and op in ("udiv", "sdiv"):
        valid.append(f"(= (bvmul {bits} {b}) {a})")
    else:
        require(not flags, flags)
    return formula.word(w, bits, *valid)


def incoming_pairs(text):
    w, args = match(r"phi " + TYPE + r" (.+)", text)
    pairs = [match(rf" *({VALUE}), %({NAME}) *", p)
             for p in args.removeprefix("[").removesuffix("]").split("], [")]
    return w, pairs


class Block:
    def __init__(self, formula, env, incoming, active):
        self.f = formula
        self.env = env
        self.incoming = incoming
        self.active = active

    def get(self, width, value):
        w = int(width)
        require(1 <= w <= 128, "unsupported operand width")
        if value.startswith("%"):
            arg = self.env[value]
            require(arg.width == w, "operand width mismatch")
            return arg
        if value == "poison":
            return Word(w, bv(0, w), "false")
        if value in ("true", "false"):
            require(w == 1, "bad boolean")
            return Word(w, bv(int(value == "true"), 1))
        return Word(w, bv(int(value), w))

    def instruction(self, text):
        if text.startswith("phi "):
            w, pairs = incoming_pairs(text)
            require(len(pairs) == len(self.incoming) == len({k for _, k in pairs}),
                    "ambiguous PHI")
            value = self.get(w, "poison")
            for operand, label in pairs:
                value = self.pick(self.incoming[label], self.get(w, operand), value)
            return value
        if text.startswith("select "):
            cond, w, yes, other, no = match(
                rf"select i1 ({VALUE}), {TYPE} ({VALUE}), {TYPE} ({VALUE})", text)
            flag = self.get(1, cond)
            return self.pick(flag.test(), self.get(w, yes), self.get(other, no), flag.valid)
        if text.startswith("icmp "):
            same, rel, w, x, y = match(
                rf"icmp (samesign )?(eq|ne|[us](?:lt|le|gt|ge)) {TYPE} ({VALUE}), ({VALUE})", text)
            a, b = self.get(w, x), self.get(w, y)
            op = {"eq": "=", "ne": "distinct"}.get(rel, "bv" + rel)
            valid = [a.valid, b.valid]
            if same:
                valid.append(f"(bvsge (bvxor {a.bits} {b.bits}) {bv(0, a.width)})")
            return self.f.word(1, f"(ite ({op} {a.bits} {b.bits}) #b1 #b0)", *valid)
        if text.startswith(("trunc ", "zext ", "sext ")):
            op, flags, w, x, dest = match(
                rf"(trunc|zext|sext) {FLAGS}{TYPE} ({VALUE}) to {TYPE}", text)
            a = self.get(w, x)
            n = int(dest)
            require(1 <= n <= 128, "bad cast width")
            valid = [a.valid]
            if op == "trunc":
                require(n < a.width, "bad trunc")
                bits = low(a.bits, n)
                for flag in flags.split():
                    require(flag in ("nsw", "nuw"), flag)
                    valid.append(f"(= {extend(bits, a.width-n, flag == 'nsw')} {a.bits})")
            else:
                require(n > a.width, "bad extension")
                bits = extend(a.bits, n - a.width, op == "sext")
                if flags:
                    require(op == "zext" and flags == "nneg ", flags)
                    valid.append(f"(bvsge {a.bits} {bv(0, a.width)})")
            return self.f.word(n, bits, *valid)
        if text.startswith(("tail call ", "call ")):
            w, op, x, y = match(
                rf"(?:tail )?call {TYPE} @llvm\.([us]m(?:in|ax))\.i\1"
                rf"\(i\1 ({VALUE}), i\1 ({VALUE})\)", text)
            a, b = self.get(w, x), self.get(w, y)
            rel = "lt" if op.endswith("min") else "gt"
            return self.pick(f"(bv{op[0]}{rel} {a.bits} {b.bits})", a, b,
                             conjunction(a.valid, b.valid))
        op, flags, w, x, y = match(rf"{OP} {FLAGS}{TYPE} ({VALUE}), ({VALUE})", text)
        a, b = self.get(w, x), self.get(w, y)
        if op in ("udiv", "sdiv", "urem", "srem"):
            # Division by zero and signed overflow are immediate UB. Poison
            # in a dividend need not be observed if the result is unused.
            safe = [self.active, b.valid, f"(distinct {b.bits} {bv(0, b.width)})"]
            if op.startswith("s"):
                minimum = bv(1 << (a.width-1), a.width)
                overflow = f"(and (= {a.bits} {minimum}) (= {b.bits} {bv(-1, b.width)}))"
                safe.append(f"(not (and {a.valid} {overflow}))")
            self.active = self.f.bind(conjunction(*safe))
        return binary(self.f, op, flags.split(), a, b)

    def pick(self, cond, yes, no, valid="true"):
        require(yes.width == no.width, "different arm widths")
        return self.f.word(yes.width, f"(ite {cond} {yes.bits} {no.bits})",
                           valid, f"(ite {cond} {yes.valid} {no.valid})")


def function(header, lines):
    # Only scalar inputs with unrestricted bit patterns. Do not silently
    # interpret a parameter range as an unconditional value.
    ret, name, args = match(
        rf"define (?:(?:internal|private|dso_local|noundef|zeroext|signext|fastcc|"
        rf"range\(i\d+ -?\d+, -?\d+\)) )*{TYPE} @({NAME})\(([^()]*)\)[^{{}}]*\{{", header)
    params = []
    for param in args.split(", ") if args else []:
        width, reg = match(rf"{TYPE} (?:(?:noundef|zeroext|signext) )*(%{NAME})", param)
        require(1 <= int(width) <= 64, "unsupported parameter")
        params.append((int(width), reg))
    require(1 <= int(ret) <= 128, "unsupported result")
    blocks = {}
    for raw in lines:
        line = raw.partition(";")[0].strip()
        line = re.sub(r", !llvm\.loop !\d+$", "", line)
        if not line:
            continue
        if line.endswith(":"):
            (label,) = match(rf"({NAME}):", line)
            require(label not in blocks, "duplicate block")
            blocks[label] = []
        else:
            if not blocks:
                label = str(sum(r[1:].isdigit() for _, r in params))
                blocks[label] = []
            blocks[label].append(line)
    require(blocks and all(blocks.values()), "missing instructions")
    ranges = re.findall(r"range\(i(\d+) (-?\d+), (-?\d+)\)", header)
    require(len(ranges) <= 1, "multiple result ranges")
    for width, _, _ in ranges:
        require(width == ret, "wrong result range")
    return name, params, int(ret), blocks, ranges


def returned(block, end, ret, ranges):
    w, token = match(rf"ret {TYPE} ({VALUE})", end)
    require(int(w) == ret, "return width mismatch")
    word = block.get(w, token)
    validity = [block.active, word.valid]
    for _, start, end in ranges:
        # Half-open circular intervals use arithmetic at the result width.
        distance = f"(bvsub {word.bits} {bv(int(start), ret)})"
        span = bv(int(end) - int(start), ret)
        validity.append(f"(bvult {distance} {span})")
    return extend(word.bits, 128-ret), conjunction(*validity)


def graph(formula, fn):
    _, params, ret, blocks, ranges = fn
    env = {reg: Word(w, low(f"x{i}", w)) for i, (w, reg) in enumerate(params)}
    outgoing = {}
    predecessors = {b: set() for b in blocks}
    for b, body in blocks.items():
        end = body[-1]
        if end.startswith("ret "):
            outgoing[b] = ()
        elif end.startswith("br label "):
            outgoing[b] = match(rf"br label %({NAME})", end)
        else:
            _, *edges = match(rf"br i1 ({VALUE}), label %({NAME}), label %({NAME})", end)
            require(edges[0] != edges[1], "parallel edges")
            outgoing[b] = edges
        for target in outgoing[b]:
            predecessors[target].add(b)
    entry = next(iter(blocks))
    incoming = defaultdict(dict)
    defined, result = [], bv(0, 128)
    for b in TopologicalSorter(predecessors).static_order():
        edges = incoming[b]
        require((b == entry) == (not edges), "unreachable block")
        active = formula.bind("(or " + " ".join(edges.values()) + ")") if edges else "true"
        block = Block(formula, env, edges, active)
        for line in blocks[b][:-1]:
            reg, expr = match(rf"(%{NAME}) = (.*)", line)
            require(reg not in env, "duplicate register")
            env[reg] = block.instruction(expr)
        end = blocks[b][-1]
        targets = outgoing[b]
        if len(targets) == 2:
            cond = block.get(1, end.split()[2].rstrip(","))
            for dst, predicate in zip(targets, [cond.test(), f"(not {cond.test()})"]):
                incoming[dst][b] = formula.bind(conjunction(block.active, cond.valid, predicate))
        elif targets:
            incoming[targets[0]][b] = block.active
        else:
            value, domain = returned(block, end, ret, ranges)
            defined.append(domain)
            result = formula.bind(f"(ite {block.active} {value} {result})", 128)
    require(defined, "no return")
    return formula.bind("(or " + " ".join(defined) + ")"), result


def execution(f, fn, limit):
    """Explore finite control flow without guessing a loop invariant.

    Keep separate environments for paths. Every PHI must read its incoming
    value from the *old* environment before any assignment at block entry.
    A path left in the frontier needs an explicit infeasibility proof.
    """
    _, params, ret, blocks, ranges = fn
    initial = {reg: Word(w, low(f"x{i}", w)) for i, (w, reg) in enumerate(params)}
    pending = [(next(iter(blocks)), None, initial, "true", limit)]
    defined, result, frontier = [], bv(0, 128), []
    visits = 0
    while pending:
        b, predecessor, prior, active, remaining = pending.pop()
        if not remaining:
            frontier.append(active)
            continue
        visits += 1
        require(visits <= 2048, "symbolic path budget exceeded")
        env = prior.copy()
        block = Block(f, env, {}, active)
        phi = True
        for line in blocks[b][:-1]:
            reg, expr = match(rf"(%{NAME}) = (.*)", line)
            if expr.startswith("phi "):
                require(phi, "PHI after ordinary instructions")
                w, pairs = incoming_pairs(expr)
                choices = [v for v, label in pairs if label == predecessor]
                require(len(choices) == 1, "missing or ambiguous edge")
                env[reg] = Block(f, prior, {}, active).get(w, choices[0])
            else:
                phi = False
                env[reg] = block.instruction(expr)
        end = blocks[b][-1]
        if end.startswith("ret "):
            value, domain = returned(block, end, ret, ranges)
            defined.append(domain)
            result = f.bind(f"(ite {block.active} {value} {result})", 128)
        elif end.startswith("br label "):
            dst, = match(rf"br label %({NAME})", end)
            pending.append((dst, b, env, block.active, remaining - 1))
        else:
            reg, yes, no = match(rf"br i1 ({VALUE}), label %({NAME}), label %({NAME})", end)
            cond = block.get(1, reg)
            for dst, test in ((yes, cond.test()), (no, f"(not {cond.test()})")):
                guard = f.bind(conjunction(block.active, cond.valid, test))
                pending.append((dst, b, env, guard, remaining - 1))
    require(defined, "no return within the block bound")
    done = f.bind("(or " + " ".join(defined) + ")")
    live = f.bind("(or " + " ".join(frontier) + ")") if frontier else "false"
    return done, result, live


def prove(solver, source, target, negative=False, limit=0, incomplete=False):
    require(len(source[1]) == len(target[1]) and source[2] <= 64 and target[2] in (64, 128) and
            all(w == 64 for w, _ in target[1]), "bad wrapper signature")
    f = Formula()
    for i in range(len(source[1])):
        f.lines.append(f"(declare-const x{i} (_ BitVec 64))")
    if limit:
        valid, native, unfinished = execution(f, source, limit)
        complete, generated, late = execution(f, target, limit)
        f.lines.extend(["(push)", f"(assert (or {unfinished} (and {valid} {late})))",
                        "(check-sat)", "(pop)"])
    else:
        valid, native = graph(f, source)
        complete, generated = graph(f, target)
    # SAT first rules out vacuous proofs. Only an UNSAT counterexample query
    # is accepted. Preserve the original precondition across the two queries.
    f.lines.extend([f"(assert {valid})", "(check-sat)",
                    f"(assert (or (not {complete}) (distinct {native} {generated})))",
                    "(check-sat)"])
    answers = subprocess.check_output([solver, "-in"], input="\n".join(f.lines) + "\n",
                                      text=True, timeout=75).splitlines()
    coverage = ["sat" if incomplete else "unsat"] if limit else []
    expected = coverage + ["sat", "sat" if negative else "unsat"]
    require(answers == expected, f"{source[0]} expected {expected}, got {answers}")


def output(cmd):
    return subprocess.check_output(cmd, timeout=120, text=True)


def canonical(path):
    data = subprocess.check_output(["llvm-as", path, "-o", "-"], timeout=60)
    return subprocess.check_output(["llvm-dis", "-o", "-", "-"], input=data, timeout=60).decode()


def definitions(ir):
    return re.findall(r"^(define [^\n]+)\n(.*?)^\}", ir, re.M | re.S)


def compile_entry(work, code, index, fn):
    name, params = fn[:2]
    binding = f'pub const NAME_{index}: &str = "{name}";'
    require(code.count(binding) == 1, "missing named fixed entry")
    signature = ", ".join(f"x{i}:u64" for i in range(len(params)))
    words = ", ".join(f"x{i}" for i in range(len(params)))
    bridge = f"""
#[inline(never)]
pub fn remelt_output({signature}) -> u128 {{
    match entry_{index}(&[{words}], u64::MAX) {{
        Ok(v) => u128::from(v),
        Err(_) => 1u128 << 64,
    }}
}}
"""
    src, ir = work / "probes.rs", work / "out.ll"
    src.write_text(code + bridge)
    output(["rustc", "--edition=2024", "--crate-type=lib", "-O", "-Cpanic=abort",
            "-Cllvm-args=-inline-threshold=5000", "--emit=llvm-ir", src, "-o", ir])
    text = ir.read_text()
    tag = "; probes::remelt_output\n"
    require(text.count(tag) == 1, "cannot uniquely identify the rustc wrapper")
    body = [s for s in text.split(tag)[1].split("\n}", 1)[0].splitlines()
            if not s.startswith(";")]
    require("remelt_output" in body[0], "unexpected wrapper name")
    return function(body[0], body[1:])


def validate(remelt, solver, work, path, only=None, mutate=False, limit=0):
    # Take one snapshot for both LLVM and Remelt. No source rewriting.
    frozen = work / "input.ll"
    frozen.write_bytes(path.read_bytes())
    ir = canonical(frozen)
    all_functions = definitions(ir)
    require(len(all_functions) == len(re.findall("^define ", ir, re.M)),
            "unrecognized definitions")
    selected = [(i, function(header, body.splitlines()))
                for i, (header, body) in enumerate(all_functions)
                if only is None or f"@{only}(" in header]
    require(selected and (only is None or len(selected) == 1), "missing entry")
    for flags in ([], ["--opt"]):
        code = output([remelt, "emit", frozen, *flags])
        for i, fn in selected:
            target = compile_entry(work, code, i, fn)
            prove(solver, fn, target, limit=limit)
            print(f"{fn[0]} {flags or ['default']}: nonempty domain, no mismatch")
        if mutate:
            changed = code.replace("wrapping_add", "wrapping_sub", 1)
            require(changed != code, "missing arithmetic mutation site")
            i, fn = selected[0]
            prove(solver, fn, compile_entry(work, changed, i, fn), negative=True)
            print("Generated arithmetic mutation detected")


SMOKE = """define i32 @mix(i32 %x, i32 %y) {
  %p = xor i32 %x, 129
  %q = add i32 %p, %y
  %z = lshr i32 %q, 3
  %v = xor i32 %q, %z
  ret i32 %v
}
define i16 @choose(i16 %x, i16 %y) {
entry:
  %neg = icmp slt i16 %x, 0
  br i1 %neg, label %left, label %right
left:
  %a = xor i16 %x, %y
  br label %join
right:
  %b = sub i16 %x, %y
  br label %join
join:
  %value = phi i16 [ %a, %left ], [ %b, %right ]
  ret i16 %value
}
"""


LOOP = """define i32 @sum(i32 %x) {
entry:
  %n = and i32 %x, 7
  br label %loop
loop:
  %i = phi i32 [ 0, %entry ], [ %j, %loop ]
  %a = phi i32 [ %x, %entry ], [ %b, %loop ]
  %j = add i32 %i, 1
  %b = add i32 %a, %i
  %c = icmp ult i32 %j, %n
  br i1 %c, label %loop, label %end
end:
  ret i32 %b
}
"""


def controls(solver):
    # A wrong precondition can hide a result mismatch even when the expression
    # text looks identical. Check both directions and an unobserved poison.
    header = "define i64 @f(i64 %x) {"
    plain = function(header, ["%r = add i64 %x, 1", "ret i64 %r"])
    strict = function(header, ["%r = add nsw i64 %x, 1", "ret i64 %r"])
    selected = function(header, ["%r = add i64 %x, 1",
                                 "%s = select i1 false, i64 poison, i64 %r",
                                 "ret i64 %s"])
    prove(solver, plain, strict, negative=True)
    prove(solver, strict, plain)
    prove(solver, plain, selected)
    print("Definedness controls passed")
    # With a three-block bound we can only see the first trip. Even two
    # identical graphs must fail coverage when their paths can run longer.
    loop = function("define i64 @loop(i64 %x) {", [
        "start:", "br label %loop", "loop:",
        "%i = phi i64 [ %x, %start ], [ %next, %loop ]",
        "%next = sub i64 %i, 1", "%done = icmp eq i64 %i, 0",
        "br i1 %done, label %exit, label %loop", "exit:", "ret i64 %i",
    ])
    prove(solver, loop, loop, limit=3, incomplete=True)
    print("Insufficient loop bound detected")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("remelt")
    cli.add_argument("z3")
    cli.add_argument("input", type=Path, nargs="?")
    cli.add_argument("--function")
    cli.add_argument("--max-blocks", type=int, default=0,
                     help="enable bounded control flow and prove coverage within this bound")
    args = cli.parse_args()
    require(0 <= args.max_blocks <= 256, "block limit must be between 0 and 256")
    with tempfile.TemporaryDirectory() as temp:
        work = Path(temp)
        if args.input:
            validate(args.remelt, args.z3, work, args.input, args.function, limit=args.max_blocks)
        else:
            require(not args.function, "pass input.ll with --function")
            controls(args.z3)
            # Straight-line and DAG entries can use different lowering paths.
            for i, body in enumerate(SMOKE.split("define ")[1:]):
                fixture = work / "fixture.ll"
                fixture.write_text("define " + body)
                validate(args.remelt, args.z3, work, fixture, mutate=i == 0)
            fixture = work / "loop.ll"
            fixture.write_text(LOOP)
            validate(args.remelt, args.z3, work, fixture, limit=20)


if __name__ == "__main__":
    main()
