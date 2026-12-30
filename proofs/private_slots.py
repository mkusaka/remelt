"""Check the escape guards and the module-wide allocation census for promotion."""
from itertools import product
from pathlib import Path
import re
import subprocess
import sys


def one(source, pattern):
    hit, = re.findall(pattern, source, re.S | re.M)
    return hit


def escapes(source, definitions):
    # Resolve the variable bound to every Val field from the actual enum.
    # Values in optional returns escape iff present and private.
    variants = one(definitions, r"^pub enum Inst \{(.*?)^\}")
    body = one(source, r"let escapes = \|v\| matches!\(v,Reg\(r\) if slots\[r\].is_some\(\)\);"
               r"\s*match \*inst \{(.*?)^            \}")
    # Only outer arms start at this indentation. Reject wrapped or
    # unrecognized arms so no new operand silently escapes inspection.
    lines = [re.fullmatch(r"(.+?) => (.*)", line).groups()
             for line in re.findall(r"^                (\S[^\n]*)$", body, re.M)
             if not line.startswith("}")]
    specials = {"Alloca", "Gep", "Store", "Load", "Nop", "_"}
    seen = set()
    exercised = 0
    for lhs, rhs in lines:
        patterns, _, condition = lhs.partition(" if ")
        for pattern in patterns.split(" | "):
            variant = pattern.split("(")[0]
            seen.add(variant)
            if variant in specials:
                continue
            types = one(variants, rf"^    {variant}\(([^\n]+)\),$").split(", ")
            names = pattern[len(variant)+1:-1].split(", ")
            values = [v for v, t in zip(names, types, strict=True) if t in ("Val", "Option<Val>")]
            if "_" in values or not values or len(set(values)) != len(values) or rhs != "(),":
                raise ValueError(f"review operand binding: {pattern}")
            guard = condition.replace("!v.is_some_and(escapes)", "!escapes(v)")
            checked = [one(term, r"^!escapes\((\w+)\)$") for term in guard.split(" && ")]
            for flags in product((False, True), repeat=len(values)):
                state = dict(zip(values, flags))
                admitted = all(not state[v] for v in checked)
                if admitted == any(flags):
                    return False
                exercised += 1
    if seen != specials | {"Bin", "Cmp", "Select", "Fma", "Unary", "Cast", "Ret"}:
        raise ValueError("review promotion variants")
    # A GEP preserves the tracked root. Only a checked memory operand may
    # name it. The field proof separately handles address and width checks.
    for part in [
        "Gep(d, Reg(base), stride, width, Imm(index)) => { let Some(loc) = slots[base] else",
        "slots[d] = Some(Location { offset: off as u32, ..loc });",
        "Store(w, v, Reg(p)) if !escapes(v) => { let Some(loc) = slots[p] else",
        "Load(d, w, Reg(p)) => { let Some(loc) = slots[p] else",
        "Nop => (), _ => continue 'function,",
    ]:
        if " ".join(body.split()).count(part) != 1:
            return False
    return exercised


def census(source, interpreter):
    # Census all interpreter arms that can issue a dynamic allocation ID.
    arms = re.split(r"^                (\w+)\([^\n]*?\) => ", interpreter, flags=re.M)
    calls = r"\bm\.(?:alloc|heap_alloc|heap_resize|stack_array)\("
    allocations = [name for name, arm in zip(arms[1::2], arms[2::2]) if re.search(calls, arm)]
    if len(allocations) != len(re.findall(calls, interpreter)):
        raise ValueError("review the dispatch of allocating operations")
    if sorted(allocations) != ["Alloca", "Calloc", "Malloc", "Realloc", "StackArray"]:
        raise ValueError(f"review dynamic allocation sites: {allocations}")
    blocked = one(source, r"matches!\(\s*i,\s*(Call\(\.\.\).*?)\n            \)")
    counted = one(source, r"\.filter\(\|i\| matches!\(i, ([^\n]+)\)\)\s*\.count\(\);")
    compare = one(source, r"if private.len\(\) (==|<=|>=|!=) allocations \{")
    relation = {"==": "=", "!=": "distinct", "<=": "<=", ">=": ">="}[compare]

    for part in [
        "if module.functions.iter().any(|f| { f.blocks.iter().flatten().any(|i| { matches!(",
        "}) }) { return 0; }",
        "let allocations = module .functions .iter() .flat_map(|f| f.blocks.iter().flatten())",
        "if f.blocks.len() != 1 { continue; }",
        "for (i, inst) in f.blocks[0].iter().enumerate() {",
        "slots[d] = Some(Location { root: d, offset: 0, size: n, }); rewrites.push((i, Nop));",
        "for (idx, inst) in rewrites { if matches!(f.blocks[0][idx], Alloca(..)) { private.push((id, idx));",
        "for (id, idx) in private { module.functions[id].blocks[0][idx] = Nop; }",
    ]:
        if " ".join(source.split()).count(part) != 1:
            raise ValueError(f"review allocation planning: {part}")

    def names(pattern):
        return [one(piece.strip(), r"^(\w+)\(\.\.\)$") for piece in pattern.split("|")]

    blocked = names(blocked)
    counted = names(counted)
    if not set(counted).issubset(allocations):
        raise ValueError("review allocation census")
    active = [name for name in allocations if name not in blocked]
    declarations = "".join(f"(declare-const {name} Int)\n(assert (>= {name} 0))\n"
                           for name in allocations)
    disabled = "".join(f"(assert (= {name} 0))\n" for name in allocations if name in blocked)
    return f"""(set-logic QF_LIA)
{declarations}{disabled}
(declare-const private Int)
(assert (<= 0 private Alloca))
(define-fun erase () Bool ({relation} private (+ {' '.join(counted)})))
(define-fun retained () Int (- (+ {' '.join(active)}) private))
(assert (and (> private 0) (distinct erase (= retained 0))))
(check-sat)
(reset)
"""


if __name__ == "__main__":
    source = Path("src/opt.rs").read_text()
    definitions = Path("src/lib.rs").read_text()
    interpreter = Path("src/interpreter.rs").read_text()
    count = escapes(source, definitions)
    if not count:
        raise ValueError("missing address escape guard")
    for test in [" && !escapes(b)", " && !escapes(c)", " if !escapes(v)"]:
        if escapes(source.replace(test, "", 1), definitions):
            raise ValueError(f"undetected escape mutation: {test}")
    tests = [census(source, interpreter)]
    for token in [" | Malloc(..)", " | Calloc(..)", " | Realloc(..)", "| StackArray(..)"]:
        tests.append(census(source.replace(token, ""), interpreter))
    tests.append(census(source.replace("Alloca(..) | Malloc(..)", "Malloc(..)"), interpreter))
    tests.append(census(source.replace("== allocations", "<= allocations"), interpreter))
    replies = subprocess.check_output([sys.argv[1], "-in"], input="".join(tests), text=True, timeout=120)
    if replies.split() != ["unsat"] + ["sat"] * 6:
        raise ValueError(f"review allocation census: {replies}")
    print(f"Checked {count} private-operand combinations, allocation census and nine controls")
