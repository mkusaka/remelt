"""Check recognition and observation of the two closed string intervals."""
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def compact(text):
    return "".join(re.sub(r"//[^\n]*", "", text).split())


def extract(parser):
    body, = re.findall(r"^fn string_intervals\(.*?^}", parser, re.M | re.S)
    prefix = """
    fn string_intervals(blocks: &mut [Vec<Inst>], uses: &[Use], regs: usize, strlen: usize) {
        let mut lengths = BTreeMap::new();
        for inst in blocks.iter().flatten() {
            if let Inst::Call(Some(d), id, args) = inst
                && *id == strlen && let [base] = args.as_slice()
            {
                lengths.insert(*d, *base);
            }
        }
        if lengths.len() < 2 { return; }
        let mut reads = vec![0usize; regs];
        for u in uses { reads[u.reg] += 1; }
        for block in blocks {
            for i in 4..block.len() {
                let [
                    Inst::Gep(ea, a, 1, 64, Val::Reg(n)),
                    Inst::Cmp(x, px, 64, Val::Reg(left), b2),
                    Inst::Gep(eb, b, 1, 64, Val::Reg(m)),
                    Inst::Cmp(y, py, 64, Val::Reg(right), a2),
                    Inst::Select(_, Val::Reg(cond), Val::Imm(LITERAL), Val::Reg(other)),
                ] = &mut block[i - 4..=i] else { continue; };
                if """
    pattern = re.escape(compact(prefix)).replace("LITERAL", "([01])")
    found = re.fullmatch(pattern + r'([^{}]+)\{\*px="(\w+)"\.into\(\);\*py="(\w+)"\.into\(\);\}\}\}\}', compact(body))
    if not found:
        raise ValueError("review interval recognizer")
    return found.groups()


def guard(condition):
    # Independent facts permit even combinations impossible in a valid
    # SSA program. A matched select consumes each comparison at least once.
    facts = ['px=="pult"', 'py=="pult"', 'ea==left', 'eb==right', 'a==a2', 'b==b2',
             'lengths.get(n)==Some(&*a)', 'lengths.get(m)==Some(&*b)', 'x==cond', 'y==other']
    variables = {term: f"t{i}" for i, term in enumerate(facts)}
    decls = "\n".join(f"(declare-const {x} Bool)" for x in variables.values())
    variables.update({'reads[*x]==1': '(= rx 1)', 'reads[*y]==1': '(= ry 1)'})
    actual = " ".join(variables[term] for term in condition.split("&&"))
    wanted = " ".join(f"t{i}" for i in range(len(facts)))
    return f"""(set-logic QF_LIA)
{decls}
(declare-const rx Int)
(declare-const ry Int)
(assert (and (>= rx 0) (>= ry 0) (=> t8 (> rx 0)) (=> t9 (> ry 0))))
(assert (distinct (and {actual}) (and {wanted} (= (- rx 1) 0) (= (- ry 1) 0))))
"""


def arithmetic(runtime, row, observe="result"):
    literal, _, first, second = row
    # Arbitrary low halves cover every successful checked GEP, including
    # endpoints at the limits of the representable signed offset range.
    text = compact(runtime)
    mask, = re.findall(r"fnpack\(ptr:u64,offset:u32\)->u64\{\(ptr&(0x[\da-f_]+)u64\)\|\(offsetasu64\)\}", text)
    if text.count('Ok(pack(ptr,offsetasu32))') != 1 or text.count('"ult"=>a<b,') != 1:
        raise ValueError("review GEP packing or numeric comparison")
    op = {"ult": "bvult", "ule": "bvule", "ugt": "bvugt"}
    # Compare the allowed observation with a tag-free reference. For a
    # negative control let one raw predicate escape instead of the select.
    observation = (f"(distinct {observe} reference)" if observe == "result" else
                   f"(and (not same) (distinct {observe} {observe}Swap))")
    return f"""(set-logic QF_BV)
(declare-const a (_ BitVec 64))
(declare-const b (_ BitVec 64))
(declare-const endA (_ BitVec 32))
(declare-const endB (_ BitVec 32))
(define-fun tag ((p (_ BitVec 64))) (_ BitVec 32) ((_ extract 63 32) p))
(define-fun low ((p (_ BitVec 64))) (_ BitVec 32) ((_ extract 31 0) p))
(define-fun pack ((p (_ BitVec 64)) (o (_ BitVec 32))) (_ BitVec 64)
  (bvor (bvand p (_ bv{int(mask,16)} 64)) ((_ zero_extend 32) o)))
(define-fun same () Bool (= (tag a) (tag b)))
(define-fun ea () (_ BitVec 64) (pack a endA))
(define-fun eb () (_ BitVec 64) (pack b endB))
(define-fun x () Bool ({op[first]} ea b))
(define-fun y () Bool ({op[second]} eb a))
(define-fun result () Bool (ite x {'true' if literal == '1' else 'false'} y))
(define-fun xSwap () Bool ({op[first]} (pack b endA) (concat (tag a) (low b))))
(define-fun ySwap () Bool ({op[second]} (pack a endB) (concat (tag b) (low a))))
(define-fun reference () Bool (or (not same) (bvult endA (low b)) (bvult endB (low a))))
; For actual non-wrapping intervals, use the greater start as a witness
; when disjointness is false, and rule out every witness when it is true.
(declare-const i (_ BitVec 32))
(define-fun closed () Bool (and (bvule (low a) endA) (bvule (low b) endB)))
(define-fun shared ((k (_ BitVec 32))) Bool
  (and same (bvule (low a) k) (bvule k endA) (bvule (low b) k) (bvule k endB)))
(define-fun witness () (_ BitVec 32) (ite (bvult (low a) (low b)) (low b) (low a)))
(assert (or (and closed result (shared i))
            (and closed (not result) (not (shared witness)))
            (distinct (tag ea) (tag a)) (distinct (tag eb) (tag b))
            (and same (or (distinct x (bvult endA (low b))) (distinct y (bvult endB (low a)))))
            (and (not same) (not (xor x y)))
            {observation}))
"""


def entries(compiler):
    base = Path("tests/intervals.ll").read_text()
    cases = []
    for a, b, expected in [
        ("@a", "@b", 1), ("@b", "@a", 1), ("@a", "@a", 0),
        ("@a", "getelementptr (i8, ptr @a, i64 3)", 0),
        ("getelementptr (i8, ptr @a, i64 3)", "@a", 0),
        ("@a", "getelementptr (i8, ptr @a, i64 1)", 0),
    ]:
        cases.append((base.replace("ptr @a, ptr @b", f"ptr {a}, ptr {b}"), expected))
    for old, new in [
        ("ret i1 %ok", "ret i1 %x"),
        ("ret i1 %ok", "ret i1 %y"),
        ("ret i1 %ok", "%z = or i1 %ok, %x\n  ret i1 %z"),
        ("ret i1 %ok", "%z = or i1 %y, %ok\n  ret i1 %z"),
        ("ret i1 %ok", "br label %exit\nexit:\n  %z = phi i1 [ %x, %entry ]\n  ret i1 %z"),
        ("select i1 %x, i1 true, i1 %y", "select i1 %y, i1 true, i1 %x"),
        ("%x, i1 true", "%x, i1 false"),
        ("%eb, %a", "%eb, %b"),
        ("%ea, %b", "%ea, %a"),
        ("ptr %a, i64 %n", "ptr %a, i64 %m"),
        ("ptr %b, i64 %m", "ptr %b, i64 %n"),
        ("%m = call i64 @strlen(ptr %b)", "%m = call i64 @strlen(ptr %a)"),
        ("%eb = getelementptr", "%pad = add i64 %n, 0\n  %eb = getelementptr"),
    ]:
        cases.append((base.replace(old, new), None))
    body = """r[4] = gep(r[0], 1, 64, r[2])?;
r[5] = u64::from((r[4] & mask(64)) < (r[1] & mask(64)));
r[6] = gep(r[1], 1, 64, r[3])?;
r[7] = u64::from((r[6] & mask(64)) < (r[0] & mask(64)));
r[8] = if r[5] != 0 { 1u64 } else { r[7] };"""
    if len(set(ir for ir, _ in cases)) != 19:
        raise ValueError("review interval fixture substitutions")
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "intervals.ll"
        for ir, expected in cases:
            path.write_text(ir)
            for flags in ([], ["--opt"]):
                text = subprocess.check_output([compiler, "emit", path, *flags], text=True)
                run = subprocess.run([compiler, "run", path, *flags, "--", "probe"],
                                     capture_output=True, text=True)
                if expected is None:
                    ok = (text.count('cmp("pult",64,') == 2 and run.returncode != 0 and
                          "unsupported guest pointer ordering" in run.stderr)
                else:
                    ok = (text.count(body) == 1 and run.returncode == 0 and
                          run.stdout.strip() == str(expected))
                if not ok:
                    raise ValueError(f"review interval lowering: {flags}, {run}, {ir}")
    print("38 interval emission and interpreter cases passed")


if __name__ == "__main__":
    entries(sys.argv[1])
    parser = Path("src/parser.rs").read_text()
    runtime = Path("src/runtime.rs").read_text()
    for part in [
        'if let Some(&(strlen, _)) = self.signatures.get("strlen") {'
        'string_intervals(&mut blocks, &self.uses, self.defs.len(), strlen); }',
        'let reg = self.reg(c)?; self.uses.push(Use { reg, edge_to: None, ty,'
        'block: self.block, pos: self.pos, line: self.line, });',
    ]:
        if compact(parser).count(compact(part)) != 1:
            raise ValueError("review interval invocation or use tracking")
    row = extract(parser)
    tests = [guard(row[1]), arithmetic(runtime, row)]
    for term in row[1].split("&&"):
        altered = row[1].split("&&")
        altered.remove(term)
        tests.append(guard("&&".join(altered)))
    for old, new in [('Val::Imm(1)', 'Val::Imm(0)'), ('*px = "ult"', '*px = "ule"'),
                     ('*py = "ult"', '*py = "ugt"')]:
        tests.append(arithmetic(runtime, extract(parser.replace(old, new))))
    tests.append(arithmetic(runtime.replace('0xffff_ffff_0000_0000u64', '0x7fff_ffff_0000_0000u64'), row))
    tests.extend(arithmetic(runtime, row, raw) for raw in ("x", "y"))
    shape = arithmetic(runtime, row)
    for old, new in [("(bvule k endA)", "(bvult k endA)"),
                     ("(bvule k endB)", "(bvult k endB)"),
                     ("(low b) (low a)))", "(low a) (low b)))")]:
        tests.append(shape.replace(old, new, 1))
    answers = subprocess.check_output([sys.argv[2], "-in"], text=True, timeout=300,
        input="".join(test + "(check-sat)\n(reset)\n" for test in tests))
    if answers.split() != ["unsat"] * 2 + ["sat"] * 21:
        raise ValueError(f"review string interval checks: {answers}")
    print("String interval admission and tag independence verified with 21 controls")
