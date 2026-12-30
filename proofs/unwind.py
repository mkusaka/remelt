"""Bounded correspondence of generated throw dispatch and recursive invoke."""
from pathlib import Path
import re
import subprocess
import sys


def compact(text):
    return "".join(re.sub(r"//[^\n]*", "", text).split())


def require(text, fragment):
    if compact(text).count(compact(fragment)) != 1:
        raise ValueError(f"review exception transition: {fragment}")


def source():
    code = Path("src/codegen.rs").read_text()
    interp = Path("src/interpreter.rs").read_text()
    runtime = Path("src/runtime.rs").read_text()
    depth, = re.findall(r'if callers\.len\(\) >= (\d+) \{ return Err', code)
    require(interp, f'''Invoke(d, target, args, normal, exceptional) => {{
        if depth >= {depth} {{ return Err("call depth"); }}
        let target = match target {{
            crate::InvokeTarget::Local(id) => *id,
            crate::InvokeTarget::Callback(ptr, targets) => targets
                .iter().copied().find(|&id| crate::function_token(id) == r(ptr))
                .ok_or("invalid indirect target")?,
        }};
        let values: Vec<_> = args.iter().map(r).collect();
        let boundary = m.mark();
        prev = pc;
        pc = match eval(module, target, &values, m, depth + 1) {{''')
    require(interp, '''Err("uncaught exception") if m.exception.is_some() => {
        m.restore(boundary);
        *exceptional
    }
    Err(trap) => return Err(trap),''')
    require(interp, '''Raise(object) => {
        m.exception = Some(r(object));
        return Err("uncaught exception");
    }''')
    require(code, '''fr.prev={block}; fr.handler=Some({exceptional});
        fr.pc=({id},{normal},0); fr.destination={dest:?}; callers.push(fr); fr=child;''')
    require(code, 'let mut child = Frame::new({target}, {}, m.mark());')
    require(code, 'let mut child = Frame::new(id,count,m.mark());')
    require(code, 'let mut parent = parent; parent.handler = None;')
    require(code, '''Raise(v) => {
        writeln!(s,"m.exception = Some({});",expr(v)).unwrap();
        writeln!(s, "{}", UNWIND)
    }''')
    require(runtime, '''pub(crate) fn restore(&mut self, mark: usize) {
        for _ in mark..self.stack.len() {
            if let Some((_, index)) = self.stack.pop() {
                self.release(index);
            }
        }
    }''')
    # Project a successful pop to one lower frame number. Refuse to
    # apply the model if any statement in the production loop changes.
    body, = re.findall(r'const UNWIND: &str = r#"(.*?)"#;', code, re.S)
    if compact(body) != compact('''loop {
        m.restore(fr.mark);
        let Some(parent) = callers.pop() else { return Err("uncaught exception"); };
        fr = parent;
        if let Some(target) = fr.handler.take() {
            fr.pc = (fr.pc.0, target, 0);
            fr.destination = None;
            break;
        }
    }'''):
        raise ValueError("review emitted unwind loop")
    if int(depth) != 63:
        raise ValueError("review bounded caller count")
    return int(depth)


def model(limit):
    # The recursive specification selects the largest pending invoke
    # below the throwing frame. In a recursive call, mark[i+1] is the
    # boundary saved by the invoke in frame i. Frame zero is the root.
    smt = ["(set-logic QF_LIA)"]
    for v in "depth expected boundary pad".split():
        smt.append(f"(declare-const {v} Int)")
    smt += [f"(assert (<= 0 depth {limit}))", "(assert (<= (- 1) expected))",
            "(assert (< expected depth))"]
    for i in range(limit + 1):
        smt.append(f"(declare-const mark{i} Int)")
        smt.append(f"(assert (<= {f'mark{i-1}' if i else 0} mark{i}))")
    for i in range(limit):
        smt += [f"(declare-const handler{i} Bool)", f"(declare-const target{i} Int)",
                f"(assert (=> (and (< {i} depth) handler{i}) (>= expected {i})))",
                f"(assert (=> (= expected {i}) (and handler{i} "
                f"(= boundary mark{i+1}) (= pad target{i}))))"]
    # Unroll the emitted loop from the highest possible active frame.
    # A chosen frame freezes the result of the first successful pop.
    for name, value in [("owner", "(- 1)"), ("stack", f"mark{limit}"), ("pc", "0")]:
        smt.append(f"(define-fun {name}{limit+1} () Int {value})")
    for i in range(limit, -1, -1):
        smt += [f"(define-fun active{i} () Bool (and (<= {i} depth) (= owner{i+1} (- 1))))",
                f"(define-fun stack{i} () Int (ite active{i} mark{i} stack{i+1}))"]
        if i:
            smt += [f"(define-fun hit{i} () Bool (and active{i} handler{i-1}))",
                    f"(define-fun owner{i} () Int (ite hit{i} {i-1} owner{i+1}))",
                    f"(define-fun pc{i} () Int (ite hit{i} target{i-1} pc{i+1}))"]
    # Uncaught errors close the instance; stack0 models final generated
    # restoration, with no observation of the interpreter's failed state.
    smt.append("""(assert (or (distinct owner1 expected)
        (ite (= expected (- 1)) (distinct stack0 mark0)
             (or (distinct stack0 boundary) (distinct pc1 pad)))))
(check-sat)""")
    return "\n".join(smt)


def check(solver, query, expected):
    out = subprocess.run([solver, "-in"], input=query, capture_output=True, text=True,
                         timeout=45, check=True)
    if out.stdout.split() != [expected] or out.stderr:
        raise ValueError(f"expected {expected}, got {out.stdout} {out.stderr}")


def selectors(solver):
    runtime = Path("src/runtime.rs").read_text()
    require(runtime, """let selector = if mask & (1u16 << tag) != 0 {
        tag
    } else if let Some(other) = fallback {
        other
    } else {
        return Ok(None);
    };
    self.exception = None;
    Ok(Some((ptr, u64::from(selector))))""")
    require(Path("src/interpreter.rs").read_text(), """
        let Some((ptr, tag)) = m.enter_pad(*mask, *default)? else {
            return Err("uncaught exception");
        };""")
    require(Path("src/codegen.rs").read_text(), '''writeln!(s,
        "let Some((object,tag)) = m.enter_pad({mask},{default:?})? else {{").unwrap();
        s.push_str(UNWIND);''')
    # A direct per-clause test is independent of the dynamic shift.
    # 255 is a model-only encoding of None, distinct from cleanup (0).
    cases = " ".join(f"(and (= tag (_ bv{i} 16)) (= ((_ extract {i} {i}) mask) #b1))"
                     for i in range(1, 16))
    query = f"""(set-logic QF_BV)
(declare-const tag (_ BitVec 16))
(declare-const mask (_ BitVec 16))
(declare-const fallback (_ BitVec 16))
(assert (and (bvuge tag #x0001) (bvule tag #x000f)))
(assert (or (= fallback #x0000) (= fallback #x0010) (= fallback #x00ff)))
(define-fun matches () Bool (distinct (bvand mask (bvshl #x0001 tag)) #x0000))
(define-fun result () (_ BitVec 16) (ite matches tag fallback))
(assert (distinct result (ite (or {cases}) tag fallback)))
(check-sat)"""
    check(solver, query, "unsat")
    check(solver, query.replace("bvshl #x0001", "bvshl #x0002"), "sat")
    check(solver, query.replace("ite matches tag fallback", "ite matches tag #x0000"), "sat")


def enum_tags(solver):
    # The bit set represents both built-in and previously admitted types.
    # Prove one insertion for arbitrary occupancy, including exhaustion.
    source = Path("src/enum_exceptions.rs").read_text()
    require(source, """let tag = (1..=14)
                .find(|id| types.values().all(|(used, _)| used != id))
                .ok_or("too many exception descriptors")?;
            if types.insert(symbol, (tag, 0)).is_some() {
                return Err(fail());
            }""")
    types = Path("src/exceptions.rs").read_text()
    ids = re.findall(r'"([a-zA-Z]+)" => \((\d+), [1248]\),', types.split("if types.insert",1)[0])
    if sorted(int(tag) for _,tag in ids) != list(range(1,16)) or ("PKc","15") not in ids:
        raise ValueError("review reserved scalar exception tags")

    def choice(last, test):
        term = "#x0000"
        for tag in range(last,0,-1):
            bit = f"#x{1 << tag:04x}"
            term = f"(ite (= (bvand used {bit}) {test}) {bit} {term})"
        return term

    query = """(set-logic QF_BV)
(declare-const used (_ BitVec 16))
(define-fun free () (_ BitVec 16) (bvand (bvnot used) #x7ffe))
(define-fun selected () (_ BitVec 16) CHOICE)
(assert (or (distinct selected (bvand free (bvneg free)))
            (distinct (bvand used selected) #x0000)
            (distinct (= selected #x0000) (= free #x0000))))
(check-sat)"""
    check(solver, query.replace("CHOICE", choice(14, "#x0000")), "unsat")
    for wrong in [choice(13, "#x0000"), choice(15, "#x0000"), choice(14, "#x0002")]:
        check(solver, query.replace("CHOICE", wrong), "sat")


def mixed_catches(solver):
    # Preserve the same SSA object across a rethrow. Only the ordinary
    # end_catch path emits a free. Check the fragments before projecting
    # the tag of that object through the two handlers below.
    parser = Path("src/exceptions.rs").read_text()
    require(parser, '"x" => (11, 8), "y" => (12, 8),')
    require(parser, """let &(tag, _) = types.get(name).ok_or_else(fail)?;
        let bit = 1u16 << tag;
        if mask & bit != 0 { return Err(fail()); }
        mask |= bit;""")
    require(parser, r'''if invocation.starts_with("void @__cxa_rethrow(") {
        let object = active.take().ok_or_else(fail)?;''')
    require(parser, r'''*n += 1;
        writeln!(out, "\x01invoke \x01throw ptr %{object} to label %{edges}").unwrap();
    } else if invocation.starts_with("void @__cxa_throw(") {''')
    require(parser, r'''if let Some(count) = rethrowing.take() {
        writeln!(out, "\x01catch.edges {count}").unwrap();
    } else {
        let obj = active.take().ok_or_else(fail)?;
        writeln!(out, "call void @free(ptr %{obj})").unwrap();
    }''')
    require(Path("src/interpreter.rs").read_text(), """RaiseTo(object, _, target) => {
        m.exception = Some(r(object)); prev = pc; pc = *target; continue 'blocks;
    }""")
    require(Path("src/codegen.rs").read_text(), '''RaiseTo(v,_,to) => writeln!(s,
        "m.exception = Some({}); fr.prev = {block}; fr.pc = ({id},{to},0);", expr(v)),''')

    # One-hot bits use the insertion rule established by enum_tags.
    # The input kind is nominal and independent of the assigned bit.
    # 00 = cache, 01 = store, 10 = long long, 11 = unsigned long long.
    query = """(set-logic QF_BV)
(declare-const used (_ BitVec 16))
(declare-const kind (_ BitVec 2))
(define-fun fresh ((taken (_ BitVec 16))) (_ BitVec 16)
  (let ((free (bvand (bvnot taken) #x7ffe))) (bvand free (bvneg free))))
(define-fun x () (_ BitVec 16) #x0800)
(define-fun y () (_ BitVec 16) #x1000)
(define-fun occupied () (_ BitVec 16) (bvor used x y))
(define-fun cache () (_ BitVec 16) (fresh occupied))
(define-fun store () (_ BitVec 16) (fresh (bvor occupied cache)))
(assert (distinct store #x0000))
(define-fun thrown () (_ BitVec 16)
  (ite (= kind #b00) cache (ite (= kind #b01) store (ite (= kind #b10) x y))))
(define-fun selected () (_ BitVec 16) (bvand thrown (bvor cache x)))
(define-fun inner () Bool (distinct selected #x0000))
(define-fun resumed () (_ BitVec 16) (ite inner selected thrown))
(define-fun outer () (_ BitVec 2)
  (ite (= resumed store) #b01 (ite (= resumed cache) #b00
    (ite (= resumed x) #b10 #b11))))
(assert (or (distinct inner (or (= kind #b00) (= kind #b10)))
            (distinct outer kind)
            (= (bvand resumed (bvor store cache x y)) #x0000)))
(check-sat)"""
    check(solver, query, "unsat")
    for old, new in [("fresh (bvor occupied cache)", "fresh occupied"),
                     ("bvor cache x", "bvor cache y"),
                     ("ite inner selected thrown", "ite inner x thrown")]:
        if query.count(old) != 1:
            raise ValueError("review mixed catch negative control")
        check(solver, query.replace(old, new), "sat")


def main(solver):
    enum_tags(solver)
    selectors(solver)
    mixed_catches(solver)
    query = model(source())
    check(solver, query, "unsat")
    # Distinguish the caller's own mark from its callee's entry mark,
    # and distinguish skipping a handler from an ordinary pop.
    for old, new in [("ite active1 mark1 ", "ite active1 mark0 "),
                     ("and active1 handler0", "and active1 false"),
                     ("ite hit2 target1 ", "ite hit2 target0 ")]:
        if query.count(old) != 1:
            raise ValueError("review unwind negative control")
        check(solver, query.replace(old, new), "sat")
    print("Unwind selection, saved stack boundary and landing target checked through 63 callers")


if __name__ == "__main__":
    main(sys.argv[1])
