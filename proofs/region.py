"""Check argument order, aliasing and return checks in the shared-region path."""
from pathlib import Path
import re
import subprocess
import sys


def require(source, expected):
    if "".join(source.split()).count("".join(expected.split())) != 1:
        raise ValueError(f"review region path: {expected}")


def extract():
    region = Path("src/region.rs").read_text()
    maximum, = re.findall(r"if args.len\(\) > (\d+) \{", region)
    inline, = re.findall(r"let mut inline = \[0; (\d+)\];", region)
    require(region, """
        fn resolve(self, base: u64, size: u64) -> Result<u64, &'static str> {
            match self {
                Self::Scalar(value) => Ok(value),
                Self::Null => Ok(0),
                Self::Offset(offset) if offset <= size && offset <= u64::from(u32::MAX) => {
                    Ok(base | offset)
                }
                Self::Offset(_) => Err("region offset"),
            }
        }""")
    require(region, """
        ) -> Result<u64, &'static str> {
            if args.len() > LIMIT {return Err("argument count");}
            let mut inline = [0; CAPACITY];
            let mut spill;
            let words = if let Some(short) = inline.get_mut(..args.len()) {
                short
            } else {
                spill = vec![0; args.len()];
                &mut spill[..]
            };
            for (slot, arg) in words.iter_mut().zip(args) {
                *slot = arg.resolve(base, size)?;
            }
            invoke(words)
        }""".replace("LIMIT", maximum).replace("CAPACITY", inline))
    require(region, """
        fn region_result(value: u64, base: u64, size: u64) -> Result<u64, &'static str> {
            if value == 0 {return Ok(u64::MAX);}
            let offset = value & u64::from(u32::MAX);
            if value >> 32 != base >> 32 || offset > size {return Err("region result");}
            Ok(offset)
        }""")
    # Check ordering at both generated call sites and in the borrowed view.
    code = Path("src/codegen.rs").read_text()
    require(code, """
        with_buffer(bytes, &[], fuel, |m, base| {
            let value = region_words(args, base[0], size, |words| execute(name, words, m))?;
            if POINTER {region_result(value, base[0], size)} else {Ok(value)}
        })""")
    require(code, """
        let size = bytes.len() as u64;
        let mut remaining = fuel.checked_sub(size).ok_or("out of fuel")?;
        if bytes.len() > MEMORY_LIMIT {return Err("memory limit".into());}
        let value = region_words(args, 1u64 << 32, size, |words| region_entry(name, words, &mut remaining))?;
        let output = if POINTER {region_result(value, 1u64 << 32, size)?} else {value};
        remaining.checked_sub(size).ok_or("out of fuel")?;
        Ok(output)""")
    require(Path("src/buffer.rs").read_text(), """
        machine.charge(size)?;
        let ptr = machine.alloc_buffer(bytes)?;
        let result = buffer_arguments::<16>(ptr, args, |all| execute(&mut machine, all))?;
        machine.charge(size)?;""")
    view = re.sub(r"//.*", "", Path("src/borrowed.rs").read_text())
    require(view, """
        let size = bytes.len() as u64;
        fuel = fuel.checked_sub(size).ok_or("out of fuel")?;
        if bytes.len() > MEMORY_LIMIT {return Err("memory limit");}
        let result = execute(&mut fuel)?;
        fuel.checked_sub(size).ok_or("out of fuel")?;
        Ok(result)""")
    require(view, """
    let base = 1u64 << 32;
    let size = bytes.len() as u64;
    view_transfer(bytes, fuel, |remaining| {
        let value = region_words(args, base, size, |words| {
            let (&first, rest) = words.split_first().ok_or("argument count")?;
            execute(bytes, first, rest, remaining)
    })?;
    if POINTER {region_result(value, base, size)} else {Ok(value)}""")
    require(Path("src/runtime.rs").read_text(), "const MEMORY_LIMIT: usize = 16 * 1024 * 1024;")
    return int(maximum), int(inline)


# The base is aligned to a guest allocation and non-null. The specification
# uses subtraction from it, independently of the mask and ID comparison.
POINTERS = """(set-logic QF_BV)
(define-sort Word () (_ BitVec 64))
(declare-const id (_ BitVec 32))
(declare-const size Word)
(declare-const x Word)
(declare-const y Word)
(declare-const result Word)
(assert (distinct id #x00000000))
(define-fun base () Word (concat id #x00000000))
(define-fun mask () Word #x00000000ffffffff)
(define-fun valid ((v Word)) Bool (and (bvule v size) (bvule v mask)))
(define-fun resolve ((v Word)) Word (bvor base v))
(define-fun offset () Word (bvand result mask))
(define-fun null () Bool (= result (_ bv0 64)))
(define-fun accepts () Bool
  (or null (and (= ((_ extract 63 32) result) id) (bvule offset size))))
(define-fun returned () Word (ite null #xffffffffffffffff offset))
(define-fun delta () Word (bvsub result base))
(assert (or
  (distinct (valid x) (and (bvule x size) (= ((_ extract 63 32) x) #x00000000)))
  (and (valid x) (distinct (resolve x) (bvadd base x)))
  (and (valid x) (valid y) (distinct (= x y) (= (resolve x) (resolve y))))
  (distinct accepts (or null (and (bvuge result base) (bvule delta size) (bvule delta mask))))
  (and accepts (distinct returned (ite null #xffffffffffffffff delta)))
  (and accepts (not null) (= returned #xffffffffffffffff))
  (and (valid x) (= result (resolve x)) (or (not accepts) (distinct returned x)))))
"""


def staging(limit, capacity):
    # bad equals n for a successful argument list, otherwise the index
    # of its first invalid argument. Only preceding slots can be written.
    return f"""(set-logic QF_UFLIA)
(declare-const n Int)
(declare-const bad Int)
(declare-const i Int)
(declare-const k Int)
(declare-fun resolved (Int) Int)
(assert (and (<= 0 n {limit}) (<= 0 bad n) (<= 0 i n) (<= 0 k bad)))
(define-fun short () Bool (<= n {capacity}))
(define-fun spill () Int n)
(define-fun length () Int (ite short n spill))
(define-fun zipped () Int (ite (< length n) length n))
(define-fun advances () Bool (and (< k zipped) (distinct k bad)))
(define-fun rejected () Bool (and (< k zipped) (= k bad)))
(define-fun invoke () Bool (= k zipped))
(define-fun prefix ((j Int)) Int (ite (< i j) (resolved i) 0))
(define-fun written () Int (ite (= i k) (resolved k) (prefix k)))
(assert (or
    (distinct short (<= n 16))
    (distinct length n)
    (distinct advances (< k bad))
    (distinct rejected (and (= k bad) (< bad n)))
    (distinct invoke (and (= bad n) (= k n)))
    (distinct (prefix 0) 0)
    (and (< k bad) (or (>= k length) (distinct written (prefix (+ k 1)))))
    (and (= k bad) (< bad n) (or (>= k length) (and (>= i k) (distinct (prefix k) 0))))
    (and (= k n) (< i n) (distinct (prefix k) (resolved i)))))
"""


def priority(limit):
    # The disposition of the body and return are symbolic. A successful
    # execution consumed spent units before conversion and output charge.
    return f"""(set-logic QF_LIA)
(declare-const n Int)
(declare-const size Int)
(declare-const fuel Int)
(declare-const spent Int)
(declare-const bad Bool)
(declare-const trap Bool)
(declare-const pointer Bool)
(declare-const foreign Bool)
(assert (and (>= n 0) (>= size 0) (>= fuel 0) (>= spent 0)
             (=> (not trap) (<= spent (ite (< fuel size) 0 (- fuel size))))))
(define-fun checked () Int (ite (and pointer foreign) 6 (ite (< (- fuel size spent) size) 7 0)))
(define-fun actual () Int
  (ite (< fuel size) 1 (ite (> size 16777216) 2 (ite (> n {limit}) 3
    (ite bad 4 (ite trap 5 checked))))))
(define-fun staged () Bool (and (>= fuel size) (<= size 16777216) (<= n 65536) (not bad)))
(define-fun done () Bool (and staged (not trap)))
(define-fun returned () Bool (and done (or (not pointer) (not foreign))))
(assert (or
  (distinct (= actual 0) (and returned (>= fuel (+ size spent size))))
  (distinct (= actual 1) (< fuel size))
  (distinct (= actual 2) (and (>= fuel size) (> size 16777216)))
  (distinct (= actual 3) (and (>= fuel size) (<= size 16777216) (> n 65536)))
  (distinct (= actual 4) (and (>= fuel size) (<= size 16777216) (<= n 65536) bad))
  (distinct (= actual 5) (and staged trap))
  (distinct (= actual 6) (and done pointer foreign))
  (distinct (= actual 7) (and returned (< fuel (+ size spent size))))))
"""


if __name__ == "__main__":
    limit, capacity = extract()
    words, charges = staging(limit, capacity), priority(limit)
    tests = [POINTERS, words, charges,
             POINTERS.replace("(bvor base v)", "(bvor base (bvand v #x00000000fffffffe))"),
             POINTERS.replace("(bvule offset size)", "(bvult offset size)"),
             POINTERS.replace("id) (bvule offset", "(_ bv1 32)) (bvule offset"),
             words.replace("(resolved k)", "(resolved (+ k 1))"),
             words.replace("(ite short n spill)", "(ite short n (- spill 1))"),
             words.replace("(and (< k zipped) (distinct k bad))", "(< k zipped)"),
             priority(limit - 1),
             charges.replace("(and pointer foreign)", "(and pointer foreign (>= (- fuel size spent) size))")]
    script = "".join(q + "\n(check-sat)\n(reset)\n" for q in tests)
    answers = subprocess.check_output([sys.argv[1], "-in"], input=script, text=True, timeout=120)
    if answers.split() != ["unsat"] * 3 + ["sat"] * 8:
        raise ValueError(f"review region checks: {answers}")
    print("Region aliasing, staging and error order verified with eight negative controls")
