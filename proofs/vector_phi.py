"""Check shadow and data PHIs for a literal edge and a register edge."""
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def probe(replace):
    update = "  %w = insertelement <2 x i8> %v, i8 %y, i32 1\n" if replace else ""
    source = "%w" if replace else "%v"
    return f"""define i8 @probe(i1 %take, i1 %hi, i8 %x, i8 %y) {{
entry:
  br i1 %take, label %left, label %join
left:
  %a = insertelement <2 x i8> poison, i8 %x, i32 0
  br label %join
join:
  %v = phi <2 x i8> [ <i8 poison, i8 27>, %entry ], [ %a, %left ]
{update}  %lo = extractelement <2 x i8> {source}, i32 0
  %top = extractelement <2 x i8> {source}, i32 1
  %r = select i1 %hi, i8 %top, i8 %lo
  ret i8 %r
}}
"""


def require(text, part):
    if "".join(text.split()).count("".join(part.split())) != 1:
        raise ValueError(f"review vector PHI lowering: {part}")


def source_guards():
    vector = Path("src/vector.rs").read_text()
    require(vector, """for (incoming, x) in edges.iter_mut().zip(values) {
        incoming.push((pred, x.unwrap_or(Val::Poison)));
    }""")
    require(vector, """if source.shape != shape {
        return Err("vector phi shape mismatch".into());
    }
    *input = source.lanes[lane].unwrap_or(Val::Poison);""")
    poison = Path("src/poison.rs").read_text()
    require(poison, """for (b, v) in arms {
        incoming.push((*b, flag(*v)));
        if *v == Poison { *v = Imm(0) }
    }
    body.push(Phi(shadow, incoming));""")


def query(source, replace):
    # Check the entry and predecessor routes. The actual PHI registers can
    # differ when a later insertion kills the use of a missing lane.
    require(source, """"probe" => {
        if args.len() != 4 { return Err("argument count"); }
        let mut entry = Frame::new(0, 16, m.mark());
        entry.regs[0] = args[0] & mask(1);
        entry.regs[1] = args[1] & mask(1);
        entry.regs[2] = args[2] & mask(8);
        entry.regs[3] = args[3] & mask(8);
        entry
    },""")
    require(source, """(0,0,0) => {
        m.charge(1)?;
        fr.prev = 0; fr.pc = (0,if r[0] != 0 { 1 } else { 2 },0);
    },
    (0,1,0) => {
        m.charge(2)?;
        fr.prev = 1; fr.pc = (0,2,0);
    },
    (0,2,0) => {
        m.charge(12)?;""")
    require(source, "u64::MAX.checked_shr(64u32.saturating_sub(w)).unwrap_or(0)")
    require(source, '"bitcast" if w == out && (1..=64).contains(&w) => a,')
    require(source, "Ok(v & mask(out))")
    body, = re.findall(r'\(0,2,0\) => \{\nm\.charge\(12\)\?;\n(.*?)\nm\.restore\(fr.mark\);',
                       source, re.S)
    lines = iter(body.splitlines())

    def take(pattern):
        line = next(lines)
        m = re.fullmatch(pattern, line)
        if not m:
            raise ValueError(f"unexpected vector PHI emission: {line}")
        return m.groups()

    regs = {"r[0]": "(ite take #x01 #x00)", "r[1]": "(ite hi #x01 #x00)",
            "r[2]": "x", "r[3]": "y"}

    def read(v):
        if m := re.fullmatch(r"(\d+)u64", v):
            value = int(m[1])
            if value > 255:
                raise ValueError(v)
            return f"(_ bv{value} 8)"
        return regs[v]

    def assign(dst, value):
        if dst in regs or not re.fullmatch(r"r\[(?:[0-9]|1[0-5])\]", dst):
            raise ValueError(dst)
        regs[dst] = value

    targets, = take(r"\((.+),\)=match fr.prev \{")
    direct, = take(r"0=>\((.+),\),")
    left, = take(r"1=>\((.+),\),")
    take(r'_=>return Err\("phi edge"\),};')
    for dest, a, b in zip(targets.split(","), direct.split(","), left.split(","), strict=True):
        assign(dest, f"(ite take {read(b)} {read(a)})")
    for line in lines:
        if guard := re.fullmatch(r'if (r\[\d+\])!=0\{return Err\("poison consumed"\)}', line):
            trap = f"(distinct {read(guard[1])} #x00)"
            break
        if m := re.fullmatch(r'(r\[\d+\]) = cast\("bitcast", 8, (r\[\d+\]), 8\)\?;', line):
            assign(m[1], read(m[2]))
        elif m := re.fullmatch(r"(r\[\d+\]) = if (\S+) != 0 \{ (\S+) } else \{ (\S+) };", line):
            assign(m[1], f"(ite (distinct {read(m[2])} #x00) {read(m[3])} {read(m[4])})")
        else:
            raise ValueError(line)
    else:
        raise ValueError("missing poison guard")
    result, = take(r"let result = (r\[\d+\]) & mask\(8\);")
    if list(lines):
        raise ValueError("unexpected trailing instructions")
    # On the direct edge only the high lane is defined. On the left edge
    # only the low lane is defined. Insertion replaces the high lane on both.
    return f"""(set-logic QF_BV)
(declare-const take Bool) (declare-const hi Bool)
(declare-const x (_ BitVec 8)) (declare-const y (_ BitVec 8))
(define-fun missing () Bool (ite hi {'false' if replace else 'take'} (not take)))
(define-fun value () (_ BitVec 8) (ite hi {'y' if replace else '#x1b'} x))
(assert (or (distinct {trap} missing)
            (and (not missing) (distinct {read(result)} value))))
(check-sat)
"""


def verify(compiler, solver):
    source_guards()
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "probe.ll"
        for replace in (False, True):
            path.write_text(probe(replace))
            subprocess.run(["llvm-as", path, "-o", path.with_suffix(".bc")], check=True)
            for flags in ([], ["--opt"]):
                source = subprocess.check_output([compiler, "emit", path, *flags], text=True)

                def check(text, expected):
                    result = subprocess.check_output([solver, "-in"], input=query(text, replace),
                                                     text=True, timeout=30).strip()
                    if result != expected:
                        raise ValueError(f"vector PHI expected {expected}, got {result}")

                check(source, "unsat")
                high = (('cast("bitcast", 8, r[3], 8)', 'cast("bitcast", 8, r[2], 8)')
                        if replace else
                        ("1=>(0u64,r[2],1u64,0u64,)", "1=>(0u64,r[2],0u64,0u64,)"))
                for before, after in [
                    high,
                    ("0=>(1u64,0u64,0u64,27u64,)", "0=>(0u64,0u64,0u64,27u64,)"),
                    ("1=>(0u64,r[2],1u64,0u64,)", "1=>(0u64,r[3],1u64,0u64,)"),
                    ("if r[1] != 0", "if r[0] != 0"),
                ]:
                    check(source.replace(before, after, 1), "sat")
                print(flags, "insert", replace, "vector PHI, guard and four controls passed")


if __name__ == "__main__":
    verify(*sys.argv[1:])
