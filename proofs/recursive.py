"""Extract the two-instruction self-call path for Verus."""
from pathlib import Path
import re

runtime = Path("src/runtime.rs").read_text()
interpreter = Path("src/interpreter.rs").read_text()
lib = Path("src/lib.rs").read_text()
value, = re.findall(r'enum Val \{.*?\n\}',lib,re.S)
direct, = re.findall(r'^    (Call\([^\n]+,)$',lib,re.M)
ret, = re.findall(r'^    (Ret\([^\n]+,)$',lib,re.M)
for field in ("pub functions: Vec<Function>,", "pub args: Vec<u32>,", "pub blocks: Vec<Vec<Inst>>,"):
    if lib.count(field) != 1:
        raise SystemExit(f"Review the type of {field}")
if interpreter.count('let Phi(dst, arms) = inst else { break };') != 1 or interpreter.count('for inst in &block[start..] {') != 1:
    raise SystemExit("Review first-instruction selection")
charge, = re.findall(r'pub\(crate\) fn charge\(&mut self, n: u64\) -> Trap<\(\)> (\{.*?\n    \})', runtime, re.S)
frame, = re.findall(r'    (let f = &module.functions\[id\];.*?\n    \})\n    let mut regs =', interpreter, re.S)
pc, = re.findall(r'    (let mut pc = 0;)', interpreter)
enter, = re.findall(r"    'blocks: loop \{\n        (let block = [^\n]+\n        m.charge\([^\n]+\n        let mut start = 0;)", interpreter)
guard, = re.findall(r'                Call\(\.\.\) \| Indirect\(\.\.\) (if depth [^\n]+,)', interpreter)
recur, = re.findall(r'                Call\(d, fid, vs\) => \{\n                    let vals: Vec<_> = vs.iter\(\).map\(r\).collect\(\);\n                    (let ret = eval\([^\n]+;)', interpreter)
if sorted(map(interpreter.index,[frame,pc,enter,guard,recur])) != list(map(interpreter.index,[frame,pc,enter,guard,recur])):
    raise SystemExit("Review the order of block execution")

print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {
type Trap<T> = Result<T, &'static str>;
struct Machine { fuel: u64 }
impl Machine {
    pub(crate) fn charge(&mut self, n: u64) -> (r: Trap<()>)
        ensures
            r is Ok <==> n <= old(self).fuel,
            r is Ok ==> final(self).fuel + n == old(self).fuel,
            r is Err ==> final(self).fuel == old(self).fuel,
            r is Err ==> r->Err_0@ == "out of fuel"@,
    CHARGE
}

VALUE
enum Inst { DIRECT RETVAR }
use Inst::*;
struct Function { args: Vec<u32>, blocks: Vec<Vec<Inst>> }
struct Module { functions: Vec<Function> }

spec fn self_call(module: &Module, id: usize) -> bool {
    &&& id < module.functions.len()
    &&& module.functions@[id as int].args.len() == 0
    &&& module.functions@[id as int].blocks.len() == 1
    &&& module.functions@[id as int].blocks@[0].len() == 2
    &&& match module.functions@[id as int].blocks@[0]@[0] {
        Call(None,fid,vs) => fid == id && vs.len() == 0,
        _ => false,
    }
    &&& module.functions@[id as int].blocks@[0]@[1] == Ret(None)
}

fn eval(module: &Module, id: usize, args: &[u64], m: &mut Machine, depth: usize) -> (r: Trap<u64>)
    requires depth < 64, self_call(module,id), args.len() == 0,
    ensures r is Err,
        old(m).fuel < 2 * (64-depth) ==> r->Err_0@ == "out of fuel"@,
        old(m).fuel >= 2 * (64-depth) ==> r->Err_0@ == "call depth"@,
        old(m).fuel >= 2 * (64-depth) ==> final(m).fuel + 2*(64-depth) == old(m).fuel,
        old(m).fuel < 2 * (64-depth) ==> final(m).fuel == old(m).fuel % 2,
    decreases 64-depth,
{
    FRAME
    PC
    ENTER
    let inst = &block[start];
    match inst {
        Call(..) GUARD
        Call(d,fid,vs) => {
            let vals: Vec<u64> = Vec::new();
            RECUR
            Ok(ret)
        }
        _ => Err("unexpected instruction"),
    }
}

fn boundary(fuel: u64) -> (r: Trap<u64>)
    ensures r is Err,
        fuel < 4 ==> r->Err_0@ == "out of fuel"@,
        fuel >= 4 ==> r->Err_0@ == "call depth"@,
{
    let mut block = Vec::new();
    block.push(Call(None,0,Vec::new()));
    block.push(Ret(None));
    let mut blocks = Vec::new();
    blocks.push(block);
    let mut functions = Vec::new();
    functions.push(Function { args: Vec::new(), blocks });
    let module = Module { functions };
    let mut m = Machine { fuel };
    eval(&module,0,&[],&mut m,62)
}
}
fn main() {}
""".replace("CHARGE",charge).replace("FRAME",frame).replace("PC",pc)
   .replace("VALUE",value).replace("DIRECT",direct).replace("RETVAR",ret)
   .replace("ENTER",enter).replace("GUARD",guard).replace("RECUR",recur))
