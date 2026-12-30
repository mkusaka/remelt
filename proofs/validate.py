"""Check concrete Remelt translations by comparing LLVM bit-vector semantics.

Only accept closed integer graphs with checked termination. Use LLVM to verify and print
the input, then independently read the optimized rustc output for a public
entry. Dispatch names use byte escapes inside Rust string literals.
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


def in_range(bits, width, start, end):
    # LLVM integer ranges are half-open circular intervals.
    distance = f"(bvsub {bits} {bv(int(start), width)})"
    span = bv(int(end) - int(start), width)
    return f"(bvult {distance} {span})"


def unary(formula, op, a, flag):
    w, x = a.width, a.bits
    valid = [a.valid]
    require((flag is not None) == (op in ("ctlz", "cttz", "abs")), "wrong unary arity")

    def part(i, n=1):
        return f"((_ extract {i+n-1} {i}) {x})"

    if op == "abs":
        if flag == "true":
            valid.append(f"(distinct {x} {bv(1 << (w-1), w)})")
        bits = f"(ite (bvslt {x} {bv(0, w)}) (bvneg {x}) {x})"
    elif op in ("bswap", "bitreverse"):
        require(op != "bswap" or w % 16 == 0, "invalid byte swap width")
        step = 8 if op == "bswap" else 1
        bits = part(0, step)
        for i in range(step, w, step):
            bits = f"(concat {bits} {part(i, step)})"
    elif op == "ctpop":
        bits = bv(0, w)
        for i in range(w):
            bits = f"(bvadd {bits} {extend(part(i), w-1)})"
    else:
        require(op in ("ctlz", "cttz"), "unknown unary intrinsic")
        if flag == "true":
            valid.append(f"(distinct {x} {bv(0, w)})")
        bits = bv(w, w)
        # Each nearer set bit supersedes every earlier candidate.
        for distance in reversed(range(w)):
            i = distance if op == "cttz" else w-1-distance
            bits = f"(ite (= {part(i)} #b1) {bv(distance, w)} {bits})"
    return formula.word(w, bits, *valid)


def incoming_pairs(text):
    w, args = match(r"phi " + TYPE + r" (.+)", text)
    pairs = [match(rf" *({VALUE}), %({NAME}) *", p)
             for p in args.removeprefix("[").removesuffix("]").split("], [")]
    unique = {}
    for value, source in pairs:
        require(unique.setdefault(source, value) == value, "inconsistent PHI predecessor")
    return w, [(value, source) for source, value in unique.items()]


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
            require(value in self.env, "undefined register or unsupported pointer use")
            arg = self.env[value]
            require(arg.width == w, "operand width mismatch")
            return arg
        if value == "poison":
            return Word(w, bv(0, w), "false")
        if value in ("true", "false"):
            require(w == 1, "bad boolean")
            return Word(w, bv(int(value == "true"), 1))
        return Word(w, bv(int(value), w))

    def intrinsic(self, text):
        range_w, start, end, w, op, args = match(
            rf"(?:tail )?call (?:range\(i(\d+) (-?\d+), (-?\d+)\) )?"
            rf"{TYPE} @llvm\.([a-z]+)\.i\4\((.+)\)", text)
        if op in ("umin", "umax", "smin", "smax"):
            x, y = match(rf"i{w} ({VALUE}), i{w} ({VALUE})", args)
            a, b = self.get(w, x), self.get(w, y)
            rel = "lt" if op.endswith("min") else "gt"
            word = self.pick(f"(bv{op[0]}{rel} {a.bits} {b.bits})", a, b,
                             conjunction(a.valid, b.valid))
        else:
            x, flag = match(rf"i{w} ({VALUE})(?:, i1 (true|false))?", args)
            word = unary(self.f, op, self.get(w, x), flag)
        if range_w is None:
            return word
        require(range_w == w, "wrong intrinsic result range")
        return self.f.word(word.width, word.bits, word.valid,
                           in_range(word.bits, word.width, start, end))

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
            return self.intrinsic(text)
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


@dataclass(frozen=True)
class Transfer:
    default: str
    width: str = ""
    key: str = ""
    cases: tuple = ()

    def destinations(self):
        return {self.default, *(target for _, target in self.cases)}

    def guards(self, block):
        if not self.key:
            yield self.default, block.active
            return
        arg = block.get(self.width, self.key)
        predicates = defaultdict(list)
        tests = []
        for value, target in self.cases:
            constant = block.get(self.width, value)
            test = block.f.bind(f"(= {arg.bits} {constant.bits})")
            predicates[target].append(test)
            tests.append(test)
        fallback = f"(not (or {' '.join(tests)}))" if tests else "true"
        predicates[self.default].append(fallback)
        for target, alternatives in predicates.items():
            # A PHI sees the predecessor block, even when multiple labels
            # in the same switch reach that successor.
            selected = f"(or {' '.join(alternatives)})"
            yield target, block.f.bind(conjunction(block.active, arg.valid, selected))


def transfer(end):
    if end.startswith("ret "):
        return None
    if end.startswith("br label "):
        target, = match(rf"br label %({NAME})", end)
        return Transfer(target)
    if end.startswith("br i1 "):
        key, yes, no = match(rf"br i1 ({VALUE}), label %({NAME}), label %({NAME})", end)
        return Transfer(no, "1", key, (("true", yes),))
    width, key, default, rest = match(
        rf"switch {TYPE} ({VALUE}), label %({NAME}) \[(.*)\]", end)
    cases = []
    case = re.compile(rf" i{width} (-?\d+|true|false), label %({NAME})(?= |$)")
    pos = 0
    while pos < len(rest):
        item = case.match(rest, pos)
        require(item, "unsupported switch case")
        cases.append(item.groups())
        pos = item.end()
    return Transfer(default, width, key, tuple(cases))


def instructions(lines):
    # LLVM renders each switch case on a separate line.
    current = []
    for raw in lines:
        line = raw.partition(";")[0].strip()
        line = re.sub(r", !llvm\.loop !\d+$", "", line)
        if not line:
            continue
        if current:
            if line == "]":
                yield " ".join(current) + "]"
                current = []
            else:
                current.append(line)
        elif line.startswith("switch ") and line.endswith("["):
            current.append(line)
        else:
            yield line
    require(not current, "unterminated switch")


def function(header, lines, records=None):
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
    for line in instructions(lines):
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
    return name, params, int(ret), blocks, ranges, records or {}


def returned(block, end, ret, ranges):
    w, token = match(rf"ret {TYPE} ({VALUE})", end)
    require(int(w) == ret, "return width mismatch")
    word = block.get(w, token)
    validity = [block.active, word.valid]
    for _, start, end in ranges:
        validity.append(in_range(word.bits, ret, start, end))
    return extend(word.bits, 128-ret), conjunction(*validity)


def private_records(ir):
    """Compute natural offsets for named, unpacked integer records."""
    # Small native integers have natural alignment by default. Require
    # explicit 8-byte ABI alignment for i64 rather than guessing its ABI.
    supported = {"8", "16", "32"}
    for layout in re.findall(r'^target datalayout = "([^"]*)"', ir, re.M):
        for spec in layout.split("-"):
            if re.match(r"a:", spec) and int(spec.split(":")[1]) != 0:
                return {}
            if re.match(r"i(?:8|16|32|64):", spec):
                kind, abi, *_ = spec.split(":")
                width = kind[1:]
                if abi == width:
                    supported.add(width)
                else:
                    supported.discard(width)

    def aligned(n, alignment):
        return (n + alignment - 1) // alignment * alignment

    records = {}
    for name, body in re.findall(rf"^(%{NAME}) = type \{{ (.+) \}}$", ir, re.M):
        members = body.split(", ")
        if not all(m.startswith("i") and m[1:] in supported for m in members):
            continue
        fields = []
        offset, alignment = 0, 1
        for member in members:
            width = member[1:]
            size = int(width) // 8
            offset = aligned(offset, size)
            fields.append((offset, width))
            offset += size
            alignment = max(alignment, size)
        records[name] = aligned(offset, alignment), tuple(fields)
    return records


PRIVATE_TYPE = rf"(?:\[(\d+) x {TYPE}\]|{TYPE}|(%{NAME}))"


@dataclass(frozen=True)
class PrivateObject:
    root: str
    width: str
    size: int
    alignment: int
    offset: int = 0
    fields: tuple = ()

    def member(self, name, index):
        require(self.width == name and self.offset == 0, "unmatched private record")
        require(0 <= index < len(self.fields), "invalid record field")
        return self.address("8", None, self.fields[index][0])

    def address(self, width, count, index):
        require(width in ("8", "16", "32", "64"), "unsupported GEP element")
        stride = int(width) // 8
        if count is not None:
            require(int(count) * stride == self.size and self.offset == 0,
                    "unmatched array GEP")
        offset = self.offset + stride * int(index)
        require(0 <= offset <= self.size, "GEP outside private object")
        return PrivateObject(self.root, self.width, self.size, self.alignment, offset, self.fields)

    def key(self, width, alignment):
        require(self.offset < self.size, "one-past stack access")
        if self.fields:
            require((self.offset, width) in self.fields, "non-field stack access")
        else:
            require(width == self.width, "partial or differently typed stack access")
        require(self.offset % (int(width) // 8) == 0, "partial stack element")
        require(int(alignment) > 0 and self.alignment % int(alignment) == 0
                and self.offset % int(alignment) == 0, "overaligned stack access")
        return self.root, self.offset


def private_layout(ir):
    # Constant GEPs use a 64-bit pointer index and a natural scalar stride.
    # Reject incompatible explicit layout overrides before building slots.
    for layout in re.findall(r'^target datalayout = "([^"]*)"', ir, re.M):
        for spec in layout.split("-"):
            if re.match(r"p0?:", spec):
                fields = spec.split(":")
                require(fields[1] == "64" and (len(fields) < 5 or fields[4] == "64"),
                        "unsupported pointer index width")
            elif re.match(r"i(?:8|16|32|64):", spec):
                kind, abi, *_ = spec.split(":")
                require(int(abi) <= int(kind[1:]), "padded private element")


class PrivateSlots:
    """Nonescaping entry allocations with a separate store per path."""

    def __init__(self, layout, entry, contents, records):
        self.records = records
        self.layout = layout
        self.entry = entry
        self.contents = contents

    @staticmethod
    def join(block, outputs):
        # A missing store on even one predecessor prevents a later load,
        # unless the join overwrites the slot first. Pick bits and poison
        # together using the same edge predicates as the SSA operands.
        incoming = iter(block.incoming.items())
        first, _ = next(incoming)
        contents = outputs[first].copy()
        for predecessor, guard in incoming:
            other = outputs[predecessor]
            contents = {p: block.pick(guard, other[p], value)
                        for p, value in contents.items() if p in other}
        return contents

    def resolve(self, pointer):
        require(pointer in self.layout, "access outside a private stack object")
        return self.layout[pointer]

    def step(self, block, line):
        if " = alloca " in line:
            require(self.entry, "allocation outside entry block")
            reg, count, width, scalar, record, alignment = match(
                rf"(%{NAME}) = alloca {PRIVATE_TYPE}, align (\d+)", line)
            if record:
                require(record in self.records, "unsupported private record")
                size, fields = self.records[record]
                width = record
            else:
                width = width or scalar
                require(width in ("8", "16", "32", "64"), "unsupported private slot width")
                size = int(count or "1") * (int(width) // 8)
                fields = ()
            require(0 < size <= 4096, "unsupported private allocation size")
            require(int(alignment) > 0, "invalid slot alignment")
            require(reg not in self.layout and reg not in block.env, "duplicate register")
            self.layout[reg] = PrivateObject(reg, width, size, int(alignment), fields=fields)
        elif " = getelementptr " in line:
            reg, count, width, scalar, record, base, first, kind, second = match(
                rf"(%{NAME}) = getelementptr (?:inbounds )?{PRIVATE_TYPE}, "
                rf"ptr (%{NAME}), i(?:32|64) (-?\d+)(?:, i(32|64) (-?\d+))?", line)
            obj = self.resolve(base)
            if record:
                require(first == "0" and kind == "32", "unsupported record indexing")
                address = obj.member(record, int(second))
            elif count is not None:
                require(first == "0" and second is not None, "unsupported array indexing")
                address = obj.address(width, count, second)
            else:
                require(second is None, "unsupported scalar indexing")
                address = obj.address(scalar, None, first)
            # A loop may revisit a constant GEP. It must have the same root
            # and byte offset every time, independently of the path.
            require(reg not in block.env and self.layout.get(reg, address) == address,
                    "nonconstant private address")
            self.layout[reg] = address
        elif line.startswith("store "):
            width, value, pointer, alignment = match(
                rf"store {TYPE} ({VALUE}), ptr (%{NAME}), align (\d+)", line)
            key = self.resolve(pointer).key(width, alignment)
            self.contents[key] = block.get(width, value)
        elif " = load " in line:
            reg, width, pointer, alignment = match(
                rf"(%{NAME}) = load {TYPE}, ptr (%{NAME}), align (\d+)", line)
            key = self.resolve(pointer).key(width, alignment)
            require(key in self.contents, "uninitialized private slot")
            # A repeated visit in a loop redefines the previous load result.
            require(reg not in self.layout, "duplicate register")
            # Preserve both the stored bit pattern and its poison condition.
            block.env[reg] = self.contents[key]
        else:
            return False
        return True


def graph(formula, fn, source=False):
    _, params, ret, blocks, ranges, records = fn
    env = {reg: Word(w, low(f"x{i}", w)) for i, (w, reg) in enumerate(params)}
    outgoing = {b: transfer(body[-1]) for b, body in blocks.items()}
    predecessors = {b: set() for b in blocks}
    for b, branch in outgoing.items():
        if branch:
            for target in branch.destinations():
                predecessors[target].add(b)
    entry = next(iter(blocks))
    incoming = defaultdict(dict)
    layout, outputs = {}, {}
    defined, result = [], bv(0, 128)
    for b in TopologicalSorter(predecessors).static_order():
        edges = incoming[b]
        require((b == entry) == (not edges), "unreachable block")
        active = formula.bind("(or " + " ".join(edges.values()) + ")") if edges else "true"
        block = Block(formula, env, edges, active)
        slots = None
        if source:
            outputs[b] = PrivateSlots.join(block, outputs) if edges else {}
            slots = PrivateSlots(layout, b == entry, outputs[b], records)
        for line in blocks[b][:-1]:
            if slots is not None and slots.step(block, line):
                continue
            reg, expr = match(rf"(%{NAME}) = (.*)", line)
            require(reg not in env, "duplicate register")
            env[reg] = block.instruction(expr)
        end = blocks[b][-1]
        if outgoing[b]:
            for target, guard in outgoing[b].guards(block):
                incoming[target][b] = guard
        else:
            value, domain = returned(block, end, ret, ranges)
            defined.append(domain)
            result = formula.bind(f"(ite {block.active} {value} {result})", 128)
    require(defined, "no return")
    return formula.bind("(or " + " ".join(defined) + ")"), result


def execution(f, fn, limit, source=False):
    """Explore finite control flow without guessing a loop invariant.

    Keep separate environments for paths. Every PHI must read its incoming
    value from the *old* environment before any assignment at block entry.
    A path left in the frontier needs an explicit infeasibility proof.
    """
    _, params, ret, blocks, ranges, records = fn
    initial = {reg: Word(w, low(f"x{i}", w)) for i, (w, reg) in enumerate(params)}
    layout = {}
    pending = [(next(iter(blocks)), None, initial, {}, "true", limit)]
    defined, result, frontier = [], bv(0, 128), []
    visits = 0
    while pending:
        b, predecessor, prior, memory, active, remaining = pending.pop()
        if not remaining:
            frontier.append(active)
            continue
        visits += 1
        require(visits <= 2048, "symbolic path budget exceeded")
        env = prior.copy()
        block = Block(f, env, {}, active)
        phi = True
        slots = PrivateSlots(layout, predecessor is None, memory.copy(), records) if source else None
        for line in blocks[b][:-1]:
            if slots is not None and slots.step(block, line):
                phi = False
                continue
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
        else:
            for dst, guard in transfer(end).guards(block):
                pending.append((dst, b, env, slots.contents if source else {},
                                guard, remaining - 1))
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
        valid, native, unfinished = execution(f, source, limit, source=True)
        complete, generated, late = execution(f, target, limit)
        f.lines.extend(["(push)", f"(assert (or {unfinished} (and {valid} {late})))",
                        "(check-sat)", "(pop)"])
    else:
        valid, native = graph(f, source, source=True)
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
    signature = ", ".join(f"x{i}:u64" for i in range(len(params)))
    words = ", ".join(f"x{i}" for i in range(len(params)))
    if f"pub fn entry_{index}(" in code:
        require(code.count(binding) == 1, "missing named fixed entry")
        entry = f"entry_{index}(&[{words}], u64::MAX)"
    else:
        # The inline stack backend exposes only run(). Give rustc a constant
        # entry name and keep the full dispatcher in the compiled consumer.
        require(f'"{name}" =>' in code, "missing dispatch name")
        escaped = "".join(f"\\x{b:02x}" for b in name.encode("ascii"))
        entry = f'run("{escaped}", &[{words}], u64::MAX)'
    bridge = f"""
#[inline(never)]
pub fn remelt_output({signature}) -> u128 {{
    match {entry} {{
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


def validate(remelt, solver, work, path, only=None, mutate=False, limit=0, optimized_only=False):
    # Take one snapshot for both LLVM and Remelt. No source rewriting.
    frozen = work / "input.ll"
    frozen.write_bytes(path.read_bytes())
    ir = canonical(frozen)
    all_functions = definitions(ir)
    require(len(all_functions) == len(re.findall("^define ", ir, re.M)),
            "unrecognized definitions")
    records = private_records(ir)
    selected = [(i, function(header, body.splitlines(), records))
                for i, (header, body) in enumerate(all_functions)
                if only is None or f"@{only}(" in header]
    require(selected and (only is None or len(selected) == 1), "missing entry")
    if any(" = getelementptr " in line or " = alloca %" in line for _, fn in selected
           for body in fn[3].values() for line in body):
        private_layout(ir)
    modes = (["--opt"],) if optimized_only else ([], ["--opt"])
    for flags in modes:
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


UNARY = """declare i16 @llvm.bswap.i16(i16)
declare i8 @llvm.bitreverse.i8(i8)
declare i8 @llvm.ctpop.i8(i8)
declare i8 @llvm.ctlz.i8(i8, i1 immarg)
declare i8 @llvm.cttz.i8(i8, i1 immarg)
declare i8 @llvm.abs.i8(i8, i1 immarg)
define i16 @bits(i8 %x, i8 %y) {
  %a = call i8 @llvm.abs.i8(i8 %x, i1 true)
  %p = call i8 @llvm.ctpop.i8(i8 %x)
  %q = call i8 @llvm.ctlz.i8(i8 %y, i1 true)
  %t = call i8 @llvm.cttz.i8(i8 %x, i1 false)
  %r = call i8 @llvm.bitreverse.i8(i8 %y)
  %b = add i8 %a, %p
  %c = xor i8 %q, %t
  %d = add i8 %b, %c
  %e = xor i8 %d, %r
  %w = zext i8 %e to i16
  %v = call i16 @llvm.bswap.i16(i16 %w)
  ret i16 %v
}
"""


SWITCH = """define i64 @choose_case(i64 %x, i64 %y) {
entry:
  switch i64 %x, label %join [
    i64 -3, label %left
    i64 5, label %join
    i64 17, label %left
  ]
left:
  %a = xor i64 %y, 99
  br label %join
join:
  %v = phi i64 [ %a, %left ], [ %y, %entry ], [ %y, %entry ]
  ret i64 %v
}
"""


PRIVATE = """define i64 @overwrite(i64 %x, i64 %y) {
  %left = alloca i64, align 8
  %right = alloca i64, align 8
  store i64 %x, ptr %left, align 8
  %a = load i64, ptr %left, align 8
  store i64 %a, ptr %right, align 8
  store i64 %y, ptr %left, align 8
  %b = load i64, ptr %right, align 8
  %c = load i64, ptr %left, align 8
  %r = sub i64 %b, %c
  ret i64 %r
}
"""


def private_path_controls(solver):
    header = "define i64 @choose(i64 %x, i64 %y) {"
    branch = [
        "entry:", "%p = alloca i64, align 8", "store i64 %x, ptr %p, align 8",
        "%c = icmp ult i64 %x, %y", "br i1 %c, label %write, label %join",
        "write:", "store i64 %y, ptr %p, align 8", "br label %join",
        "join:", "%v = load i64, ptr %p, align 8", "ret i64 %v",
    ]
    source = function(header, branch)
    larger = function(header, ["%c = icmp ult i64 %x, %y",
                               "%r = select i1 %c, i64 %y, i64 %x", "ret i64 %r"])
    for limit in (0, 3):
        prove(solver, source, larger, limit=limit)
        for stale in ("%x", "%y"):
            prove(solver, source, function(header, ["ret i64 " + stale]),
                  negative=True, limit=limit)
        missing = function(header, branch[:2] + branch[3:])
        try:
            if limit:
                execution(Formula(), missing, limit, source=True)
            else:
                graph(Formula(), missing, source=True)
        except ValueError as error:
            require(str(error) == "uninitialized private slot", str(error))
        else:
            raise ValueError("accepted a load initialized on only one path")

    loop = function(header, [
        "entry:", "%p = alloca i64, align 8", "store i64 %x, ptr %p, align 8",
        "%n = and i64 %y, 1", "br label %loop",
        "loop:", "%i = phi i64 [ 0, %entry ], [ %j, %loop ]",
        "%v = load i64, ptr %p, align 8", "%next = add i64 %v, 1",
        "store i64 %next, ptr %p, align 8", "%j = add i64 %i, 1",
        "%again = icmp ult i64 %i, %n", "br i1 %again, label %loop, label %exit",
        "exit:", "%r = load i64, ptr %p, align 8", "ret i64 %r",
    ])
    reference = function(header, ["%n = and i64 %y, 1", "%a = add i64 %x, 1",
                                  "%r = add i64 %a, %n", "ret i64 %r"])
    prove(solver, loop, reference, limit=4)
    prove(solver, loop, reference, limit=3, incomplete=True)
    stale = function(header, ["%a = add i64 %x, 1", "ret i64 %a"])
    prove(solver, loop, stale, negative=True, limit=4)
    print("Private slot branch and loop controls passed")


RECORD = """%Pair = type { i8, i32 }
define i32 @record(i32 %x, i32 %y) {
entry:
  %p = alloca %Pair, align 4
  %tag = getelementptr inbounds %Pair, ptr %p, i32 0, i32 0
  %value = getelementptr inbounds %Pair, ptr %p, i64 0, i32 1
  %alias = getelementptr i8, ptr %p, i64 4
  %byte = trunc i32 %x to i8
  store i8 %byte, ptr %tag, align 1
  store i32 %x, ptr %value, align 4
  store i32 %y, ptr %alias, align 4
  %a = load i32, ptr %value, align 4
  %t = load i8, ptr %tag, align 1
  %b = zext i8 %t to i32
  %r = xor i32 %a, %b
  ret i32 %r
}
"""


def record_controls(solver):
    def parse(text):
        [(header, body)] = definitions(text)
        return function(header, body.splitlines(), private_records(text))

    def reference(value):
        return function("define i64 @ref(i64 %x, i64 %y) {", [
            "%tag = and i64 %x, 255", f"%v = xor i64 %{value}, %tag",
            "%r = and i64 %v, 4294967295", "ret i64 %r",
        ])

    source = parse(RECORD)
    for limit in (0, 1):
        prove(solver, source, reference("y"), limit=limit)
        prove(solver, source, reference("x"), limit=limit, negative=True)
    for before, after, reason in [
        ("ptr %p, i64 4", "ptr %p, i64 1", "non-field stack access"),
        ("ptr %p, i64 4", "ptr %p, i64 8", "one-past stack access"),
        ("ptr %p, i64 4", "ptr %p, i64 0", "non-field stack access"),
        ("ptr %value, align 4", "ptr %value, align 8", "overaligned stack access"),
        ("inbounds %Pair,", "inbounds %Other,", "unmatched private record"),
        ("i32 0, i32 0", "i32 0, i32 2", "invalid record field"),
        ("{ i8, i32 }", "<{ i8, i32 }>", "unsupported private record"),
    ]:
        changed = RECORD.replace(before, after)
        require(changed != RECORD, "missing record control")
        try:
            graph(Formula(), parse(changed), source=True)
        except ValueError as error:
            require(str(error) == reason, str(error))
        else:
            raise ValueError(f"accepted {reason}")
    # Check internal and tail padding separately from the expression proof.
    sample = "%Row = type { i8, i64, i16 }"
    require(not private_records(sample), "implicitly assumed i64 alignment")
    row = private_records('target datalayout = "e-i64:64"\n' + sample)
    require(row["%Row"] == (24, ((0, "8"), (8, "64"), (16, "16"))),
            "unexpected private record layout")
    print("Private record alias, padding and stale-read controls passed")


def field_controls(solver, path):
    [(header, text)] = definitions(canonical(path))
    source = function(header, text.splitlines())
    # A register-only expression for (x XOR y) + y, modulo 2^16.
    def reference(last):
        return function("define i64 @ref(i64 %x, i64 %y) {", [
            "%mix = xor i64 %x, %y", f"%sum = add i64 %mix, %{last}",
            "%r = and i64 %sum, 65535", "ret i64 %r",
        ])

    array = text.replace("getelementptr i16, ptr %a, i64 1",
                         "getelementptr inbounds [4 x i16], ptr %a, i64 0, i32 1")
    require(array != text, "missing field indexing control")
    prove(solver, function(header, array.splitlines()), reference("y"))
    for limit in (0, 1):
        prove(solver, source, reference("y"), limit=limit)
        prove(solver, source, reference("x"), limit=limit, negative=True)
    for before, after, reason in [
        ("ptr %q, i64 -1", "ptr %q, i64 -2", "uninitialized private slot"),
        ("ptr %q, i64 -1", "ptr %q, i64 2", "one-past stack access"),
        ("ptr %p, i64 2", "ptr %p, i64 8", "GEP outside private object"),
        ("ptr %p, i64 2", "ptr %p, i64 1", "partial stack element"),
        ("ptr %p, align 2", "ptr %p, align 4", "overaligned stack access"),
    ]:
        changed = text.replace(before, after)
        require(changed != text, "missing field control")
        try:
            graph(Formula(), function(header, changed.splitlines()), source=True)
        except ValueError as error:
            require(str(error) == reason, str(error))
        else:
            raise ValueError(f"accepted {reason}")
    for layout in ("p:64:64:64:32", "i16:32"):
        try:
            private_layout(f'target datalayout = "{layout}"')
        except ValueError:
            continue
        raise ValueError("accepted unsupported private layout")
    print("Private field alias, overwrite and access controls passed")


def private_controls(solver):
    header, *body, _ = PRIVATE.splitlines()
    source = function(header, body)
    correct = function(header, ["%r = sub i64 %x, %y", "ret i64 %r"])
    stale = function(header, ["ret i64 0"])
    for limit in (0, 1):
        prove(solver, source, correct, limit=limit)
        prove(solver, source, stale, negative=True, limit=limit)
    # Neither an uninitialized read nor an unsupported access or pointer
    # escape should be treated as a successful proof.
    for before, after in [
        ("store i64 %x, ptr %left, align 8", ""),
        ("load i64, ptr %left", "load volatile i64, ptr %left"),
        ("alloca i64, align 8", "alloca i64, align 4"),
        ("ret i64 %r", "%raw = ptrtoint ptr %right to i64\n  ret i64 %raw"),
    ]:
        changed = PRIVATE.replace(before, after)
        require(changed != PRIVATE, "missing private memory control")
        header, *body, _ = changed.splitlines()
        try:
            graph(Formula(), function(header, body), source=True)
        except ValueError:
            continue
        raise ValueError("accepted an unsupported stack access")
    print("Private slot overwrite, separation and rejection controls passed")


def switch_controls(solver):
    header, *body, _ = SWITCH.splitlines()
    source = function(header, body)
    # Compare the switch to a separate expression without a branch or PHI.
    spec = function(header, [
        "%a = icmp eq i64 %x, -3",
        "%b = icmp eq i64 %x, 17",
        "%either = or i1 %a, %b",
        "%changed = xor i64 %y, 99",
        "%result = select i1 %either, i64 %changed, i64 %y",
        "ret i64 %result",
    ])
    wrong = function(header, [line.replace("i64 17,", "i64 18,") for line in body])
    for limit in (0, 3):
        prove(solver, source, spec, limit=limit)
        prove(solver, spec, source, limit=limit)
        prove(solver, spec, wrong, negative=True, limit=limit)
    print("Switch guards and shared-successor PHIs checked")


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
    # The intrinsic flag and range must constrain definedness independently.

    def leading(flag, attrs=""):
        return function(header, [f"%r = call {attrs}i64 @llvm.ctlz.i64(i64 %x, i1 {flag})",
                                 "ret i64 %r"])

    total = leading("false")
    strict = leading("true")
    bounded = leading("false", "range(i64 0, 64) ")
    prove(solver, total, strict, negative=True)
    prove(solver, total, bounded, negative=True)
    prove(solver, bounded, strict)
    prove(solver, strict, bounded)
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
    cli.add_argument("--optimized-only", action="store_true",
                     help="validate only --opt emission for the supplied module")
    cli.add_argument("--max-blocks", type=int, default=0,
                     help="enable bounded control flow and prove coverage within this bound")
    args = cli.parse_args()
    require(0 <= args.max_blocks <= 256, "block limit must be between 0 and 256")
    with tempfile.TemporaryDirectory() as temp:
        work = Path(temp)
        if args.input:
            validate(args.remelt, args.z3, work, args.input, args.function,
                     limit=args.max_blocks, optimized_only=args.optimized_only)
        else:
            require(not args.function and not args.optimized_only,
                    "pass input.ll with --function or --optimized-only")
            controls(args.z3)
            switch_controls(args.z3)
            private_controls(args.z3)
            private_path_controls(args.z3)
            fields = Path(__file__).resolve().parents[1] / "tests" / "fields.ll"
            field_controls(args.z3, fields)
            record_controls(args.z3)
            fixture = work / "record.ll"
            fixture.write_text(RECORD)
            validate(args.remelt, args.z3, work, fixture)
            validate(args.remelt, args.z3, work, fields)
            # Straight-line and DAG entries can use different lowering paths.
            for i, body in enumerate(SMOKE.split("define ")[1:]):
                fixture = work / "fixture.ll"
                fixture.write_text("define " + body)
                validate(args.remelt, args.z3, work, fixture, mutate=i == 0)
            fixture = work / "private.ll"
            fixture.write_text(PRIVATE)
            validate(args.remelt, args.z3, work, fixture)
            fixture = work / "switch.ll"
            fixture.write_text(SWITCH)
            validate(args.remelt, args.z3, work, fixture)
            fixture = work / "unary.ll"
            fixture.write_text(UNARY)
            validate(args.remelt, args.z3, work, fixture)
            fixture = work / "loop.ll"
            fixture.write_text(LOOP)
            validate(args.remelt, args.z3, work, fixture, limit=20)


if __name__ == "__main__":
    main()
