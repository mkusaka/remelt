"""Check relative-table prefix selection and the generated three-entry lookup."""
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def require(source, *fragments):
    for fragment in fragments:
        if "".join(source.split()).count("".join(fragment.split())) != 1:
            raise ValueError(f"review relative table dependency: {fragment}")


def induction():
    # Project the parser's loop onto an arbitrary successful iteration.
    relative = Path("src/relative.rs").read_text()
    parser = Path("src/parser.rs").read_text()
    stride, = re.findall(r"Val::Imm\((\d+) \* i as u64\)", relative)
    shift, = re.findall(r"pointers\.push\(\(0x8000_0000u64 \+ id as u64\) << (\d+)\);", parser)
    require(parser, """
        if id >= counts[0] {
            return Err("relative target must be read-only".into());
        }
        pointers.push((0x8000_0000u64 + id as u64) << SHIFT);
    }
    relative.insert(name, pointers);""".replace("SHIFT", shift))
    require(relative, "if !(1..=256).contains(&n) {", """
        let mut result = Val::Imm(0);
        for (i, &ptr) in targets.iter().enumerate() {
            let hit = self.temp_reg()?;
            let next = self.temp_reg()?;
            self.lowered_prefix.extend([
                Inst::Cmp(hit, "eq".into(), 64, offset, Val::Imm(STRIDE * i as u64)),
                Inst::Select(next, Val::Reg(hit), Val::Imm(ptr), result),
            ]);
            result = Val::Reg(next);
        }
        let missing = self.temp_reg()?;
        self.lowered_prefix.extend([
            Inst::Cmp(missing, "peq".into(), 64, result, Val::Imm(0)),
            Inst::Guard(Val::Reg(missing)),
        ]);
        Ok(Inst::Cast(
            self.define(dst, Ty::Ptr)?,
            "bitcast".into(),
            64,
            result,
            64,
        ))""".replace("STRIDE", stride))
    # An uninterpreted function permits equal, distinct and repeated targets.
    # The specification uses a 30-bit immutable slot, not the emitted token.
    return f"""(set-logic QF_UFBV)
(define-sort Word () (_ BitVec 64))
(declare-const offset Word)
(declare-const i Word)
(declare-fun slot (Word) (_ BitVec 30))
(define-fun index () Word (bvlshr offset (_ bv2 64)))
(define-fun valid ((n Word)) Bool
  (and (= ((_ extract 1 0) offset) #b00) (bvult index n)))
(define-fun spec ((n Word)) Word
  (ite (valid n) (concat #b10 (slot index) #x00000000) (_ bv0 64)))
(define-fun key () Word (bvmul (_ bv{stride} 64) i))
(define-fun ptr () Word
  (bvshl (bvadd #x0000000080000000 ((_ zero_extend 34) (slot i))) (_ bv{shift} 64)))
(define-fun next () Word (ite (= offset key) ptr (spec i)))
(define-fun n () Word (bvadd i (_ bv1 64)))
(assert (bvult i (_ bv256 64)))
(assert (or (distinct (spec (_ bv0 64)) (_ bv0 64))
            (bvugt key (_ bv1020 64))
            (distinct next (spec n))
            (distinct (= next (_ bv0 64)) (not (valid n)))))
(check-sat)
"""


def solve(solver, formula, expected):
    answer = subprocess.check_output([solver, "-in"], input=formula, text=True, timeout=60)
    if answer.strip() != expected:
        raise ValueError(f"relative table expected {expected}, got {answer}")


def query(source):
    require(source, r'''
        fn install(m: &mut Machine) -> Trap<()> {
        m.install_global(b"\x13")?;
        m.install_global(b"\xf1")?;
        Ok(())}''', '''
        "read_entry" => {
        if args.len() != 1 { return Err("argument count"); }
        let mut entry = Frame::new(0, 10, m.mark());
        entry.regs[0] = args[0] & mask(64);
        entry
        },''', '''
        fn mask(w: u32) -> u64 {
            u64::MAX.checked_shr(64u32.saturating_sub(w)).unwrap_or(0)
        }''', '''
        if let Some(predicate) = op.strip_prefix('p') {
            if w != 64 {
                return Err("invalid pointer width");
            }
            return match predicate {
                "eq" => Ok(u64::from(a == b)),
                "ne" => Ok(u64::from(a != b)),''',
        '"bitcast" if w == out && (1..=64).contains(&w) => a,', 'Ok(v & mask(out))')
    # Link the exact registers of the emitted three-entry example. Register
    # numbering makes an unexpected change fail closed at extraction time.
    body, = re.findall(r'\(0,0,0\) => \{\nm\.charge\(11\)\?;\n(.*?)\nm\.restore\(fr.mark\);',
                       source, re.S)
    lines = iter(body.splitlines())
    expected_slots = (0, 1, 0)
    chosen = "#x0000000000000000"
    spec = "#x0000000000000000"

    def take(pattern):
        line = next(lines)
        match = re.fullmatch(pattern, line)
        if not match:
            raise ValueError(f"review relative table emission: {line}")
        return match.groups()

    for i, slot in enumerate(expected_slots):
        flag = 3 + 2*i
        offset, = take(rf'r\[{flag}\] = u64::from\(\(r\[0\] & mask\(64\)\) == '
                       r'\((\d+)u64 & mask\(64\)\)\);')
        default = rf'r\[{flag-1}\]' if i else '0u64'
        token, = take(rf'r\[{flag+1}\] = if r\[{flag}\] != 0 \{{ (\d+)u64 }} else \{{ {default} }};')
        chosen = f"(ite (= offset (_ bv{offset} 64)) (_ bv{token} 64) {chosen})"
        target = (0x80000000 + slot) << 32
        spec = f"(ite (= index (_ bv{i} 64)) (_ bv{target} 64) {spec})"
    predicate, = take(r'r\[9\]=cmp\("p(eq|ne)",64,r\[8\],0u64\)\?;')
    op = "=" if predicate == "eq" else "distinct"
    if list(lines) != [
            'if r[9]!=0{return Err("poison consumed")}',
            'r[1] = cast("bitcast", 64, r[8], 64)?;',
            'r[2] = m.load(r[1], 8)?;',
            'let result = r[2] & mask(8);']:
        raise ValueError("review relative table result, trap or address")
    return f"""(set-logic QF_BV)
(declare-const offset (_ BitVec 64))
(define-fun index () (_ BitVec 64) (bvlshr offset (_ bv2 64)))
(define-fun valid () Bool (and (= ((_ extract 1 0) offset) #b00) (bvult index (_ bv3 64))))
(define-fun selected () (_ BitVec 64) {chosen})
(assert (or (distinct ({op} selected (_ bv0 64)) (not valid))
            (and valid (distinct selected {spec}))))
(check-sat)
"""


def verify(compiler, solver):
    test = Path("tests/relative_tables.rs").read_text()
    ir, = re.findall(r'const SOURCE: &str = r#"(.*?)"#;', test, re.S)
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "table.ll"
        path.write_text(ir)
        for flags in [[], ["--opt"]]:
            source = subprocess.check_output([compiler, "emit", path, *flags], text=True)
            check(source, solver)


def check(source, solver):
    for old, new, expected in [
        ("", "", "unsat"),
        ("== (4u64 & mask(64))", "== (5u64 & mask(64))", "sat"),
        ("{ 9223372041149743104u64 }", "{ 9223372036854775808u64 }", "sat"),
        ('cmp("peq",64,r[8]', 'cmp("pne",64,r[8]', "sat"),
    ]:
        changed = source.replace(old, new, 1)
        solve(solver, query(changed), expected)
    print("Relative table target, offset guard and three controls verified")


if __name__ == "__main__":
    compiler, solver = sys.argv[1:]
    step = induction()
    solve(solver, step, "unsat")
    solve(solver, step.replace("bvmul (_ bv4 64)", "bvmul (_ bv8 64)"), "sat")
    solve(solver, step.replace("(_ bv32 64)", "(_ bv31 64)"), "sat")
    print("Relative prefix step, slot encoding and two controls verified")
    verify(compiler, solver)
