"""Check emitted flat ptrtoaddr distances without crossing a packed offset wrap."""
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def require(source, *parts):
    source = re.sub(r"//[^\n]*", "", source)
    for part in parts:
        if "".join(source.split()).count("".join(part.split())) != 1:
            raise ValueError(f"review address-index dependency: {part}")


def formula(source, bridge):
    require(source, '''
        fn signed(v: u64, w: u32) -> i64 {
            let shift = 64 - w.clamp(1, 64);
            ((v << shift) as i64) >> shift
        }''', '''
        let displacement = signed(index, width);
        let offset = if stride == 1 {
            let sum = i64::from(ptr as i32)
                .checked_add(displacement)
                .ok_or("offset overflow")?;
            i32::try_from(sum)
        } else {''', '''
        .map_err(|_| "offset overflow")?;
        Ok(pack(ptr, offset as u32))''', '''
        fn pack(ptr: u64, offset: u32) -> u64 {
            (ptr & 0xffff_ffff_0000_0000u64) | (offset as u64)
        }''', '''
        "ptrtoaddr" if w == 64 && out == 64 => {
            if (a as i32) < 0 { return Err("negative address offset"); }
            a
        }''',
        '"bitcast" if w == out && (1..=64).contains(&w) => a,', 'Ok(v & mask(out))',
        'u64::MAX.checked_shr(64u32.saturating_sub(w)).unwrap_or(0)')
    last = 6 if bridge else 5
    require(source, f'''
        "distance" => {{
        if args.len() != 2 {{ return Err("argument count"); }}
        let mut entry = Frame::new(0, {last+1}, m.mark());
        entry.regs[0] = args[0] & mask(64);
        entry.regs[1] = args[1] & mask(32);
        entry
        }},''')
    body, = re.findall(rf'\(0,0,0\) => \{{\nm\.charge\({last}\)\?;\n(.*?)\nm\.restore\(fr.mark\);',
                       source, re.S)
    lines = body.splitlines()
    if bridge:
        if lines.pop(2) != 'r[4] = cast("bitcast", 64, r[2], 64)?;':
            raise ValueError("review address-space alias")
    first, second = re.findall(r'cast\("(ptrtoaddr|bitcast)", 64,', "\n".join(lines))
    if lines != [
            'r[2] = gep(r[0], 1, 32, r[1])?;',
            f'r[3] = cast("{first}", 64, r[0], 64)?;',
            f'r[{last-1}] = cast("{second}", 64, r[{4 if bridge else 2}], 64)?;',
            f'r[{last}] = r[{last-1}].wrapping_sub(r[3]) & mask(64);',
            f'let result = r[{last}] & mask(64);']:
        raise ValueError("review distance entry")

    def guard(op, v):
        return f"(= ((_ extract 31 31) {v}) #b0)" if op == "ptrtoaddr" else "true"

    return f"""(set-logic QF_BV)
(define-sort Word () (_ BitVec 64))
(declare-const p Word)
(declare-const n (_ BitVec 32))
(define-fun low () (_ BitVec 32) ((_ extract 31 0) p))
(define-fun index () Word ((_ sign_extend 32) n))
(define-fun sum () Word (bvadd ((_ sign_extend 32) low) index))
(define-fun q () Word (concat ((_ extract 63 32) p) ((_ extract 31 0) sum)))
(define-fun fits () Bool (= sum ((_ sign_extend 32) ((_ extract 31 0) sum))))
(define-fun accepted () Bool (and fits {guard(first, 'p')} {guard(second, 'q')}))
(define-fun limit () Word #x000000007fffffff)
(define-fun offset () Word ((_ zero_extend 32) low))
(define-fun supported () Bool (and (bvule offset limit) (bvule (bvadd offset index) limit)))
(assert (or (distinct accepted supported)
            (and accepted (distinct (bvsub q p) index))))
(check-sat)
"""


def verify(compiler, solver):
    example = Path("tests/new_ir/address.ll").read_text()
    with tempfile.TemporaryDirectory() as temp:
        path = Path(temp) / "distance.ll"
        for bridge in [False, True]:
            ir = example
            if bridge:
                ir = ir.replace("%b = ptrtoaddr ptr %q",
                                "%r = addrspacecast ptr %q to ptr addrspace(1)\n"
                                "  %b = ptrtoaddr ptr addrspace(1) %r")
            path.write_text(ir)
            for flags in [[], ["--opt"]]:
                source = subprocess.check_output([compiler, "emit", path, *flags], text=True)
                for register in [None, 0, 4 if bridge else 2]:
                    changed = source
                    if register is not None:
                        before = f'cast("ptrtoaddr", 64, r[{register}], 64)'
                        changed = source.replace(before, before.replace("ptrtoaddr", "bitcast"))
                    answer = subprocess.check_output([solver, "-in"], text=True,
                                                     input=formula(changed, bridge), timeout=120)
                    if answer.strip() != ("unsat" if register is None else "sat"):
                        raise ValueError("review ptrtoaddr guards")
    print("Flat address distances checked in both spaces and modes, including eight controls")


if __name__ == "__main__":
    verify(*sys.argv[1:])
