"""Check single-instruction consumers, including default-mode ties-to-even."""
import re
import subprocess
import sys
import tempfile
from pathlib import Path
def generate(compiler,work,w,flags, lane=None):
    ty, t = ("float","f32") if w == 32 else ("double","f64")
    mod = []
    bridges = []
    unary = ("sqrt", "floor", "ceil", "trunc", "round", "roundeven")
    ops=["fadd","fsub","fmul","fdiv","frem","fneg","fma",*unary]
    expected = {}
    for i, op in enumerate(ops):
        count = 3 if op=="fma" else 1 if op=="fneg" or op in unary else 2
        names = "abc"[:count]
        params = ", ".join(f"{ty} %{a}" for a in names)
        expr = (f"call {ty} @llvm.{op}.{t}({params})" if op=="fma" or op in unary
                else f"{op} {ty} " + ", ".join(f"%{a}" for a in names))
        expected[op] = (ty, ty, names, expr)
        if lane is None:
            instructions = f"%r = {expr}"
            fuel = 2
        else:
            # Place the symbolic argument in only the selected lane.
            # The other lane contains exact 1.0 bit patterns.
            vector = f"<2 x {ty}>"
            instructions = ""
            for a in names:
                instructions += (f"%v{a} = insertelement {vector} <{ty} 1.0, {ty} 1.0>, "
                                 f"{ty} %{a}, i32 {lane}\n ")
            if op=="fma" or op in unary:
                operands = ", ".join(f"{vector} %v{a}" for a in names)
                signature = ", ".join([vector]*count)
                mod.append(f"declare {vector} @llvm.{op}.v2{t}({signature})\n")
                operation = f"call {vector} @llvm.{op}.v2{t}({operands})"
            else:
                operation = f"{op} {vector} " + ", ".join(f"%v{a}" for a in names)
            instructions += f"%pair = {operation}\n %r = extractelement {vector} %pair, i32 {lane}"
            fuel = count + 4
        mod.append(f"define {ty} @op{i}({params}) {{\n {instructions}\n ret {ty} %r\n}}\n")
        args = ", ".join(f"{a}: {t}" for a in names)
        bits = ", ".join(f"{a}.to_bits() as u64" for a in names)
        bridges.append(f"#[inline(never)] pub fn probe_{op}({args})->{t} {{\n"
                       f" {t}::from_bits(entry_{i}(&[{bits}],{fuel}).unwrap() as u{w})\n}}\n")
    other = 96 - w
    for kind in ("uitofp", "sitofp", "fpext" if w == 64 else "fptrunc"):
        integer = kind in ("uitofp","sitofp")
        for size in ((8,16,32,64) if integer else (other,)):
            index = len(expected)
            arg = f"i{size}" if integer else ("float" if other==32 else "double")
            rust_ty = ("u" if kind=="uitofp" else "i") + str(size) if integer else f"f{size}"
            bits = f"a as u{size}" if integer else "a.to_bits()"
            name = f"{kind}{size}"
            expr = f"{kind} {arg} %a to {ty}"
            expected[name] = (ty,arg,"a",expr)
            if lane is None:
                instructions = f"%r = {expr}"
                fuel = 2
            else:
                src, dst = f"<2 x {arg}>", f"<2 x {ty}>"
                instructions = (f"%v = insertelement {src} zeroinitializer, {arg} %a, i32 {lane}\n "
                                f"%cast = {kind} {src} %v to {dst}\n "
                                f"%r = extractelement {dst} %cast, i32 {lane}")
                fuel = 5
            mod.append(f"define {ty} @op{index}({arg} %a) {{\n {instructions}\n ret {ty} %r\n}}\n")
            bridges.append(f"#[inline(never)] pub fn probe_{name}(a: {rust_ty})->{t} {{\n"
                           f" {t}::from_bits(entry_{index}(&[{bits} as u64],{fuel}).unwrap() as u{w})\n}}\n")
    if lane is None:
        for operation in ("fadd", "fmul"):
            for n in (2, 3, 4):
                index = len(expected)
                name = f"reduce_{operation}{n}"
                names = "abcde"[:n+1]
                expected[name] = (ty, ty, names, operation)
                vec = f"<{n} x {ty}>"
                intrinsic = f"@llvm.vector.reduce.{operation}.v{n}{t}"
                mod.append(f"declare {ty} {intrinsic}({ty}, {vec})\n")
                params = ", ".join(f"{ty} %{x}" for x in names)
                mod.append(f"define {ty} @op{index}({params}) {{\n")
                prev = "zeroinitializer"
                for j, x in enumerate(names[1:]):
                    mod.append(f" %v{j} = insertelement {vec} {prev}, {ty} %{x}, i32 {j}\n")
                    prev = f"%v{j}"
                mod.append(f" %r = call {ty} {intrinsic}({ty} %a, {vec} {prev})\n ret {ty} %r\n}}\n")
                args = ", ".join(f"{x}: {t}" for x in names)
                bits = ", ".join(f"{x}.to_bits() as u64" for x in names)
                bridges.append(f"#[inline(never)] pub fn probe_{name}({args})->{t} {{\n"
                               f" {t}::from_bits(entry_{index}(&[{bits}],{2*n+1}).unwrap() as u{w})\n}}\n")
    mod.append(f"declare {ty} @llvm.fma.{t}({ty},{ty},{ty})\n")
    for op in unary:
        mod.append(f"declare {ty} @llvm.{op}.{t}({ty})\n")
    path = work/"input.ll"
    path.write_text("".join(mod))
    subprocess.run(["llvm-as",path,"-o","/dev/null"],check=True)
    source = subprocess.check_output([compiler,"emit",path,*flags],text=True)
    rust = work/"probes.rs"
    rust.write_text(source+"\n".join(bridges))
    out = work/"output.ll"
    subprocess.run(["rustc", "--crate-type=lib", "--edition=2024", "-O", "-Cllvm-args=-inline-threshold=5000", "--emit=llvm-ir",
                    "-o", out, rust],check=True,timeout=120)
    return out.read_text(), expected


def check(ir, expected):
    for name, (ty, arg, names, expression) in expected.items():
        tag = f"; probes::probe_{name}\n"
        if ir.count(tag) != 1:
            raise ValueError(f"missing or duplicated probe {name}")
        function = ir.split(tag)[1].split("\n}",1)[0]
        lines = [line.strip() for line in function.splitlines() if not line.startswith(";")]
        reduction = name.startswith("reduce_")
        if len(lines)!=(len(names)+2 if reduction else 4) or not lines[1].endswith(":"):
            raise ValueError(f"unexpected control flow for {name}: {lines}")
        header, _, *body, ret = lines
        args = header.split("(",1)[1].split(")",1)[0].split(", ")
        if (not re.match(rf"define (?:noundef )?{ty} @",header)
            or len(args)!=len(names) or any(
                not re.fullmatch(rf"{arg} (?:(?:noundef|zeroext|signext) )*%{x}", param)
                for x,param in zip(names,args))):
            raise ValueError(f"unexpected signature: {header}")
        if reduction:
            prev = "%a"
            for step, x in zip(body, names[1:], strict=True):
                result, actual = step.split(" = ",1)
                # LLVM can commute a single add or multiply. The dependency
                # chain must still pair the prior result with the next lane.
                if actual not in (f"{expression} {ty} {prev}, %{x}",
                                  f"{expression} {ty} %{x}, {prev}"):
                    raise ValueError(f"{name}: unexpected reduction step {step}")
                prev = result
            if ret != f"ret {ty} {prev}":
                raise ValueError(f"{name}: unexpected return {ret}")
            continue
        inst, = body
        result, actual = inst.split(" = ",1)
        accepted = {expression}
        # rustc may lower round_ties_even to rint. The Remelt contract
        # requires default nearest-even rounding and unobservable FP flags.
        if name == "roundeven":
            accepted.add(expression.replace("@llvm.roundeven.", "@llvm.rint."))
        if actual.removeprefix("tail ") not in accepted or ret != f"ret {ty} {result}":
            raise ValueError(f"{name}: expected {expression}, got {inst}, {ret}")


def main(compiler):
    with tempfile.TemporaryDirectory() as work:
        for w in (32,64):
            for flags in ([],["--opt"]):
                for lane in (None,0,1):
                    ir, expected = generate(compiler, Path(work), w, flags, lane)
                    check(ir,expected)
                    # A genuine semantic change at a half-integer must fail.
                    wrong = re.sub(r"@llvm\.(?:roundeven|rint)\.", "@llvm.round.", ir)
                    try:
                        check(wrong, expected)
                    except ValueError as error:
                        if not str(error).startswith("roundeven:"):
                            raise
                    else:
                        raise ValueError("missed ties-away mutation")
                    if lane is None:
                        wrong = re.sub(r"( = fadd (?:float|double) [^\n]*)%c\b", r"\1%b", ir)
                        try:
                            check(wrong, {k:v for k,v in expected.items() if k.startswith("reduce_")})
                        except ValueError as error:
                            if not str(error).startswith("reduce_fadd2:"):
                                raise
                        else:
                            raise ValueError("missed reduction operand mutation")
                        print(w, flags, "6 ordered reductions")
                    print(w, flags, lane, len(expected)-1-(6 if lane is None else 0), "identical LLVM bodies and one nearest-even check")


if __name__ == "__main__":
    main(*sys.argv[1:])
