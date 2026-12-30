"""Check production unsigned comparison simplification against the runtime predicates."""
from pathlib import Path
import re

opt = Path("src/opt.rs").read_text()
runtime = Path("src/runtime.rs").read_text()


def capture(text, pattern):
    matches = re.findall(pattern, text, re.MULTILINE | re.DOTALL)
    if len(matches) != 1:
        raise SystemExit(f"Review extraction of {pattern}")
    return matches[0]


# Restrict the proof to the actual producers and consumer. In particular,
# reject changes to either immediate position or the untracked default.
interpreter = Path("src/interpreter.rs").read_text()


def checked(source, snippet):
    if " ".join(source.split()).count(" ".join(snippet.split())) != 1:
        raise SystemExit(f"Review narrowing semantics: {snippet.strip()}")


narrow = capture(opt, r"pub fn narrow_unsigned\(module: &mut Module\) -> usize \{(.*?)^\}")
checked(narrow, """
    let mut changed = 0;
    for f in &mut module.functions {
        let mut high = vec![u64::MAX; f.regs];
        for (dst, width) in f.args.iter().enumerate() {
            high[dst] = mask(*width);
        }
        for inst in f.blocks.iter_mut().flatten() {
            match *inst {
                Bin(dst, ref op, w, _, Imm(k)) | Bin(dst, ref op, w, Imm(k), _) if op == "and" => {
                    high[dst] = k & mask(w);
                }
                Cast(dst, ref op, w, _, out) if op == "zext" || op == "trunc" => {
                    high[dst] = mask(w.min(out));
                }
                Cmp(dst, ref op, _, Reg(r), Imm(k)) if
""")
checked(narrow, """
                    changed += 1;
                }
                _ => (),
            }
        }
    }
    changed
""")
checked(interpreter, """
    for (i, (&a, &w)) in args.iter().zip(&f.args).enumerate() {
        regs[i] = a & mask(w)
    }
""")
checked(interpreter, """
    Bin(d, op, w, a, b) => regs[*d] = bin(op, *w, r(a), r(b))?,
    Cmp(d, op, w, a, b) => regs[*d] = cmp(op, *w, r(a), r(b))?,
    Cast(d, op, w, a, out) => regs[*d] = cast(op, *w, r(a), *out)?,
    Select(d, c, a, b) => regs[*d] = if r(c) != 0 { r(a) } else { r(b) },
""")
checked(runtime, """
    pub(crate) fn bin(op: &str, w: u32, a: u64, b: u64) -> Trap<u64> {
        let m = mask(w);
        let (a, b) = (a & m, b & m);
        let v = match op {
""")
checked(runtime, '"and" => a & b,')
checked(runtime, '_ => return Err("invalid binary op"), }; Ok(v & m) }')
checked(runtime, """
    "zext" | "trunc" => a & mask(w),
    _ => return Err("invalid cast"),
    };
    Ok(v & mask(out))
}
""")
checked(runtime, "let (a, b) = (a & mask(w), b & mask(w)); Ok(u64::from(match op {")


# Compare immediate-only helper applications to interpreter applications
# position by position. Immediates are just the payload at that position.
def helper_call(fields, call, folding):
    names = fields.split(", ")
    immediates = []
    for i, field in enumerate(names):
        if field.startswith("Imm("):
            immediates.append(i)
            names[i] = field[4:-1]
    if len(names) != len(set(names)):
        raise SystemExit("Repeated fold operand name")
    helper, args = re.fullmatch(r"(\w+)\((.+)\)", call).groups()
    slots = []
    reads = []
    for arg in args.split(", "):
        if arg.startswith("r("):
            arg = arg[2:-1]
            reads.append(names.index(arg))
        slots.append(names.index(arg.removeprefix("*")))
    if folding and reads:
        raise SystemExit("Constant evaluation attempted a register read")
    return helper, slots, immediates if folding else reads


fold = capture(opt, r"pub fn fold\(module: &mut Module\) -> usize \{(.*?)^\}")
cases = capture(fold, r"let \(d, value\) = match inst \{\n(.*?) +Cond\(Imm\(c\), a, b\)")
if len(cases.splitlines()) != 5:
    raise SystemExit("Review fold cases")
checked(interpreter, "let r = |v: &Val| read(&regs, *v); match inst {")
checked(interpreter, "Val::Imm(x) => x,")
for name in ("Fma", "Unary", "Bin", "Cmp", "Cast"):
    left = capture(cases, rf"^ +{name}\(([^\n]+)\) => \(\*d, ([^\n]+)\),$")
    right = capture(interpreter, rf"^ +{name}\(([^\n]+)\) => regs\[\*d\] = ([^\n]+)\?,$")
    if (not all(fields.startswith("d, ") for fields, _ in (left, right)) or
            helper_call(*left, True) != helper_call(*right, False)):
        raise SystemExit(f"Review operands of {name} during constant folding")

checked(fold, """
    let mut count = 0;
    for inst in module .functions .iter_mut() .flat_map(|f| f.blocks.iter_mut().flatten())
    { let (d, value) = match inst {
""")
# Extract both the replacement and the original control decision. Check
# that the predecessor and next block are installed by the common path.
edge, cond, yes, no = capture(fold, r"""
            Cond\(Imm\(c\), a, b\) => \{
                \*inst = Br\(([^;]+)\);
                count \+= 1;
                continue;
            \}
            _ => continue,
        \};
        if let Ok\(v\) = value \{
            \*inst = Select\(d, Imm\((\w+)\), Imm\((\w+)\), Imm\((\w+)\)\);
            count \+= 1;
        \}
    \}
    count
""")
original = capture(interpreter,
    r"Br\(t\) => \*t,\s+Cond\(c, a, b\) => \{\s+(if r\(c\) .*?\})\s+\}\s+"
    r"_ => unreachable!\(\),\s+\};\s+prev = pc;\s+pc = next;\s+continue 'blocks;")
choice = capture(interpreter, r"Select\(d, c, a, b\) => regs\[\*d\] = (if [^\n]+),")
original = " ".join(original.split()).replace("r(c)", "c")
original = re.sub(r"\*([abc])\b", r"\1", original)
edge = re.sub(r"\*([abc])\b", r"\1", edge)
for operand, value in (("c", cond), ("a", yes), ("b", no)):
    choice = choice.replace(f"r({operand})", value)


guard, action = capture(
    opt, r"Cmp\(dst, ref op, _, Reg\(r\), Imm\(k\)\) if ([^\n]+) => \{\n"
         r" +let bit = match op.as_str\(\) \{(.*?)\n +\};\n"
         r" +\*inst = Select\(dst, Imm\(1\), Imm\(bit\), Imm\(bit\)\);\n"
         r" +changed \+= 1;",
)
names = ("ult", "ule", "ne", "uge", "ugt", "eq")
if sorted(re.findall(r'"(\w+)"', action)) != sorted(names) or action.count("_ => continue,") != 1:
    raise SystemExit("Review the rewritten predicates and fallback")
# Intern opcodes as distinct tags. The wildcard leaves the instruction unchanged.
action = action.replace("_ => continue,", "_ => return None,")
arms = []
for name in names:
    label = name.capitalize()
    action = action.replace(f'"{name}"', label)
    expr = capture(runtime, rf'^        "{name}" => (a [=<>!]+ b),$')
    arms.append(f"        {label} => {expr},")
print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;
verus! {
#[derive(PartialEq, Eq, Structural, Clone, Copy)]
enum Op { Ult, Ule, Ne, Uge, Ugt, Eq, Other }
use Op::*;
spec fn compare(op: Op, a: u64, b: u64) -> bool {
    match op {
""" + "\n".join(arms) + """
        Other => false,
    }
}

// m and n are the source and destination masks. They need not even
// consist of contiguous bits. The cast bound picks one of those masks.
proof fn producer_bounds(a: u64, k: u64, m: u64, n: u64, w: u32, out: u32)
    ensures
        a <= u64::MAX,
        (a & m) <= m,
        (((a & m) & (k & m)) & m) <= (k & m),
        (((k & m) & (a & m)) & m) <= (k & m),
        ((a & m) & n) <= (if w <= out { m } else { n }),
{
    assert((a & m) <= m) by(bit_vector);
    assert((((a & m) & (k & m)) & m) <= (k & m)) by(bit_vector);
    assert((((k & m) & (a & m)) & m) <= (k & m)) by(bit_vector);
    assert(((a & m) & n) <= m && ((a & m) & n) <= n) by(bit_vector);
}

// The runtime masks both operands again at the comparison. Only the
// immediate has to be canonical for the replacement premise to apply.
proof fn masked_operand(a: u64, k: u64, m: u64, high: u64, bit: u64, op: Op)
    requires
        a <= high,
        (k & m) == k,
        forall|x:u64| x <= high ==> #[trigger] compare(op,x,k) == (bit == 1),
    ensures compare(op, a & m, k & m) == (bit == 1),
{
    assert((a & m) <= a) by(bit_vector);
    assert(compare(op, a & m, k) == (bit == 1));
}

// Start with no information about any register. A value can be a
// possible result of a definition on any visit, even inside a loop.
proof fn initial_bounds(values: Seq<u64>, r: int)
    requires 0 <= r < values.len(),
    ensures values[r] <= Seq::new(values.len(), |_i:int| u64::MAX)[r],
{}

// Replacing one bound by an independently justified one preserves sound
// bounds for every register. There is no operand-order premise here.
proof fn install_bound(values: Seq<u64>, high: Seq<u64>, dst: int, bound: u64)
    requires
        values.len() == high.len(),
        0 <= dst < values.len(),
        values[dst] <= bound,
        forall|i:int| 0 <= i < values.len() ==> #[trigger] values[i] <= high[i],
    ensures
        forall|i:int| 0 <= i < values.len() ==>
            #[trigger] values[i] <= high.update(dst, bound)[i],
{
    assert forall|i:int| 0 <= i < values.len() implies
        #[trigger] values[i] <= high.update(dst, bound)[i] by {
        if i != dst {
            assert(high.update(dst, bound)[i] == high[i]);
        }
    }
}

// The shared runtime helper may return any bit pattern or trap code.
// The original instruction survives an error, so its replay must use
// the same deterministic helper and operands.
enum Write {
    Stored(Seq<u64>),
    Trapped(int),
}

spec fn commit(regs: Seq<u64>, d: int, result: Result<u64,int>) -> Write {
    match result {
        Ok(v) => Write::Stored(regs.update(d,v)),
        Err(e) => Write::Trapped(e),
    }
}

proof fn constant_result(regs: Seq<u64>, d: int, result: Result<u64,int>)
    requires 0 <= d < regs.len(),
    ensures
        commit(regs,d,result) == (match result {
            Ok(v) => commit(regs,d,Ok(""" + choice + """)),
            Err(_) => commit(regs,d,result),
        }),
{}

proof fn constant_edge(pc: usize, c: u64, a: usize, b: usize)
    ensures (pc, """ + original + """) == (pc, """ + edge + """),
{}

fn replacement(high: &[u64], r: usize, k: u64, op: Op) -> (v: Option<u64>)
    requires r < high.len(),
    ensures
        v is Some <==> high@[r as int] < k && op != Other,
        v is Some ==> forall|a:u64| a <= high@[r as int] ==>
            #[trigger] compare(op,a,k) == (v->Some_0 == 1),
        v is Some ==> v->Some_0 <= 1,
{
    if """ + guard + """ {
        let bit = match op {
""" + action + """
        };
        Some(bit)
    } else {
        None
    }
}
}
fn main() {}
""")
