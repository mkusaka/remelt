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
                     for i in range(1, 15))
    query = f"""(set-logic QF_BV)
(declare-const tag (_ BitVec 16))
(declare-const mask (_ BitVec 16))
(declare-const fallback (_ BitVec 16))
(assert (and (bvuge tag #x0001) (bvule tag #x000e)))
(assert (or (= fallback #x0000) (= fallback #x000f) (= fallback #x00ff)))
(define-fun matches () Bool (distinct (bvand mask (bvshl #x0001 tag)) #x0000))
(define-fun result () (_ BitVec 16) (ite matches tag fallback))
(assert (distinct result (ite (or {cases}) tag fallback)))
(check-sat)"""
    check(solver, query, "unsat")
    check(solver, query.replace("bvshl #x0001", "bvshl #x0002"), "sat")
    check(solver, query.replace("ite matches tag fallback", "ite matches tag #x0000"), "sat")


def main(solver):
    selectors(solver)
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
