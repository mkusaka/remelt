"""Read emitted straight-line byte-field arms, including deferred poison."""
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def probes():
    for w in (8,16,32,64):
        for n in range(1,w+1):
            yield w,n,False,f"""define i{n} @extract{w}_{n}(i{w} %x, i32 %off) {{
  %b = bitcast i{w} %x to b{w}
  %v = bitextract i{n}, b{w} %b, i32 %off
  ret i{n} %v
}}
"""
            yield w,n,True,f"""define i{w} @insert{w}_{n}(i{w} %x, i{n} %value, i32 %off) {{
  %b = bitcast i{w} %x to b{w}
  %v = bitinsert b{w} %b, i{n} %value, i32 %off
  %d = bitcast b{w} %v to i{w}
  ret i{w} %d
}}
"""


def bv(n):
    return f"(_ bv{n} 64)"


def mask(w):
    return bv((1 << int(w)) - 1)


def cut(expr, w):
    return f"(bvand {expr} {mask(w)})"


def formula(w, n, insert, body):
    regs = ["x", "v", "k"] if insert else ["x", "k"]
    names = {f"r[{i}]": value for i,value in enumerate(regs)}
    lines = ["(push)", f"(assert (= x {cut('x',w)}))",
             f"(assert (= v {cut('v',n)}))"]
    bad = []

    def val(x):
        return bv(int(x[:-3])) if x.endswith("u64") else names[x]

    def expr(s):
        if m := re.fullmatch(r'cast\("bitcast", (\d+), (\S+), \1\)\?',s):
            return cut(val(m[2]),m[1])
        if m := re.fullmatch(r'u64::from\(\((\S+) & mask\((\d+)\)\) (<=|>=) \((\S+) & mask\((\d+)\)\)\)',s):
            op = "bvule" if m[3]=="<=" else "bvuge"
            return f"(ite ({op} {cut(val(m[1]),m[2])} {cut(val(m[4]),m[5])}) {bv(1)} {bv(0)})"
        if m := re.fullmatch(r'if (\S+) != 0 \{ (\S+) \} else \{ (\S+) \}',s):
            return f"(ite (= {val(m[1])} {bv(0)}) {val(m[3])} {val(m[2])})"
        if m := re.fullmatch(r'bin\("(shl|lshr)", (\d+), (\S+), (\S+)\)\?',s):
            width = int(m[2])
            b = cut(val(m[4]),width)
            bad.append(f"(bvuge {b} {bv(width)})")
            return cut(f"(bv{m[1]} {cut(val(m[3]),width)} {b})",width)
        if m := re.fullmatch(r'\((\S+) ([&|^]) (\S+)\) & mask\((\d+)\)',s):
            op = {"&":"bvand", "|":"bvor", "^":"bvxor"}[m[2]]
            return cut(f"({op} {val(m[1])} {val(m[3])})",m[4])
        if m := re.fullmatch(r'(\S+) & mask\((\d+)\)',s):
            return cut(val(m[1]),m[2])
        raise ValueError(s)

    statements = body.strip().splitlines()
    for line in statements[:-2]:
        m = re.fullmatch(r'(r\[(\d+)\]) = (.*);',line)
        if not m or m[1] in names:
            raise ValueError(line)
        term = expr(m[3])
        names[m[1]] = 't'+m[2]
        lines.append(f"(define-fun t{m[2]} () (_ BitVec 64) {term})")
    guard = re.fullmatch(r'if (\S+)!=0\{return Err\("poison consumed"\)\}',statements[-2])
    result = re.fullmatch(r'let result = (.+);',statements[-1])
    if not guard or not result:
        raise ValueError(statements[-2:])
    # Specify the result as contiguous slices for each possible legal offset.
    bad.append(f"(distinct (= {val(guard[1])} {bv(0)}) (bvule k {bv(w-n)}))")
    value = expr(result[1])
    for pos in range(w-n+1):
        if insert:
            keep = ((1<<w)-1) ^ (((1<<n)-1)<<pos)
            expected = f"(bvor (bvand x {bv(keep)}) (bvshl v {bv(pos)}))"
        else:
            expected = f"((_ zero_extend {64-n}) ((_ extract {pos+n-1} {pos}) x))"
        bad.append(f"(and (= k {bv(pos)}) (distinct {value} {expected}))")
    lines += ["(assert (or " + " ".join(bad) + "))","(check-sat)","(pop)"]
    return "\n".join(lines)


def check(source, cases, solver):
    arms = re.findall(r'^\((\d+),0,0\) => \{\nm.charge\(\d+\)\?;\n(.*?)\nm.restore\(fr.mark\);',source,re.M|re.S)
    if len(arms)!=len(cases):
        raise ValueError(f"review emitted arm count: {len(arms)}")
    queries = ["(set-logic QF_BV)"]+[f"(declare-const {x} (_ BitVec 64))" for x in "xvk"]
    queries.append(f"(assert (= k {cut('k',32)}))")
    answers=[]
    for i,((index,body),(w,n,insert,_)) in enumerate(zip(arms,cases)):
        if i!=int(index):
            raise ValueError(index)
        queries.append(formula(w,n,insert,body))
        answers.append("unsat")
        if n==1:
            for changed in [body.replace(" <= "," >= ",1),
                            body.replace('"shl"','"lshr"',1) if insert else body.replace('"lshr"','"shl"',1)]:
                queries.append(formula(w,n,insert,changed))
                answers.append("sat")
    out=subprocess.check_output([solver,"-in"],input="\n".join(queries),text=True,timeout=360)
    if out.split()!=answers:
        raise ValueError([(i,a,b) for i,(a,b) in enumerate(zip(out.split(),answers)) if a!=b][:5])
    print(len(cases),"byte field arms and",len(answers)-len(cases),"controls verified")


if __name__=="__main__":
    cases=list(probes())
    with tempfile.TemporaryDirectory() as tmp:
        src=Path(tmp)/"probe.ll"
        src.write_text("".join(case[-1] for case in cases))
        for flags in [[],["--opt"]]:
            dst=src.with_suffix(".rs")
            subprocess.run([sys.argv[1],"emit",str(src),*flags,"-o",str(dst)],check=True)
            check(dst.read_text(),cases,sys.argv[2])
            dst.unlink()
