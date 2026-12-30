"""Verify fuel, ID issuance and the non-null heap resize transition."""
from pathlib import Path
import re

source = Path("src/runtime.rs").read_text(encoding="utf-8")


def method(signature):
    marker = "    " + signature + " {"
    if source.count(marker) != 1:
        raise SystemExit("Review the runtime method signature and extraction site")
    block = source.split(marker, 1)[1].partition("\n    }")
    if not block[1]:
        raise SystemExit("Missing method boundary")
    return "{" + block[0] + block[1]


constants = re.findall(r"^const GLOBAL_BASE: u32 = 0x8000_0000;$", source, re.MULTILINE)
if len(constants) != 1:
    raise SystemExit("Review the allocation-ID partition")

def resize():
    # Start after resolution and size conversion. Project the heap map
    # onto the unique ID for this slot. Zero is an absent key. Check the
    # order of the real remove/insert calls before replacing them.
    body = method("pub(crate) fn heap_resize(&mut self, ptr: u64, size: u64) -> Trap<u64>")
    prefix = """{
        if ptr == 0 {
            return self.heap_alloc(size, false);
        }
        if size == 0 {
            self.heap_free(ptr)?;
            return Ok(0);
        }
        let index = self.heap_index(ptr)?;
        let n = usize::try_from(size).map_err(|_| "allocation size")?;
        let old = self.storage[index].bytes.len();
"""
    commit = """        let a = &mut self.storage[index];
        let bytes = a.bytes.tracked()?;
        self.heap.remove(&a.id);
        self.next_id = id;
        a.id = id;
        a.exception_tag = 0;
        bytes.resize(n, None);
        bytes.shrink_to_fit();
        self.live = others + n;
        self.heap.insert(id, index);
        Ok(u64::from(id) << 32)
    }"""
    if not body.startswith(prefix) or not body.endswith(commit):
        raise SystemExit("Review the heap resize projection")
    guards = body[len(prefix):-len(commit)]
    if guards.count("self.live - old;") != 1:
        raise SystemExit("Review the resize accounting expression")
    guards = guards.replace("self.live - old;", "self.live - previous;")
    return "{\n" + guards + commit.replace(
        "        let a = &mut self.storage[index];\n        let bytes = a.bytes.tracked()?;\n        self.heap.remove(&a.id);",
        "        assert(self.indexed == self.allocation);\n        self.indexed = 0;",
    ).replace("a.id = id;", "self.allocation = id;").replace(
        "a.exception_tag = 0;", "self.exception_tag = 0;"
    ).replace(
        "        bytes.resize(n, None);\n        bytes.shrink_to_fit();\n", ""
    ).replace("self.heap.insert(id, index);", "self.indexed = id;").replace(
        "Ok(u64::from(id) << 32)", "Ok(id)"
    )


[limit] = [line for line in source.splitlines() if line.startswith("const MEMORY_LIMIT:")]
def allocation_policy():
    transform = Path("src/opt.rs").read_text().split("pub fn zero_malloc(",1)[1]
    stmt, = re.findall(r"        if let Malloc\(dst, size\) = \*inst \{(.*?)\n        \}", transform, re.S)
    if "changes += 1;" not in stmt:
        raise ValueError("review malloc count")
    for path, fragment in [
        ("src/interpreter.rs", 'r(n).checked_mul(r(size)).ok_or("allocation overflow")?,true,'),
        ("src/codegen.rs", 'm.heap_alloc({}.checked_mul({}).ok_or("allocation overflow")?,true)?;'),
        ("src/runtime.rs", 'self.allocate(size, true, |n| Cells::Tracked(vec![zero.then_some(0); n]))'),
        ("src/runtime.rs", 'self.allocate(size, false, |n| Cells::Tracked(vec![None; n]))'),
        ("src/runtime.rs", 'self.allocate(input.len() as u64, false, |_| Cells::Dense(input.to_vec()))'),
        ("src/runtime.rs", 'bytes: initialize(n),'),
        ("src/leaf.rs", 'self.buffer = Some(input.iter().copied().map(Some).collect());'),
        ("src/buffer.rs", 'machine.charge(size)?; let ptr = machine.alloc_buffer(bytes)?;'),
    ]:
        if "".join(Path(path).read_text().split()).count("".join(fragment.split())) != 1:
            raise ValueError(f"review zero allocation in {path}")
    return """
#[derive(Clone, Copy)]
enum Val { Imm(u64), Reg(usize) }
#[derive(Clone, Copy)]
enum Inst { Malloc(usize, Val), Calloc(usize,Val,Val), Other }
use Val::*;
use Inst::*;

fn rewrite(inst: &mut Inst)
    ensures
        match *old(inst) {
            Malloc(d, n) => *final(inst) == Calloc(d, Imm(1), n),
            _ => *final(inst) == *old(inst),
        },
{
    if let Malloc(dst, size) = *inst {
""" + stmt.replace("changes += 1;", "") + """
    }
}

fn one_element(n: u64) -> (out: Option<u64>)
    ensures out == Some(n),
{
    1u64.checked_mul(n)
}
"""

print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {
""" + allocation_policy() + """
type Trap<T> = Result<T, &'static str>;
""", constants[0], limit, """
struct Machine { fuel: u64, next_id: u32, live: usize, allocation: u32, indexed: u32, exception_tag: u8 }

impl Machine {
    fn new_id(&self) -> (r: Trap<u32>)
        ensures
            r is Ok <==> self.next_id < GLOBAL_BASE - 1,
            r is Ok ==> r->Ok_0 == self.next_id+1 && r->Ok_0 < GLOBAL_BASE,
    """, method("fn new_id(&self) -> Trap<u32>"), """

    pub(crate) fn charge(&mut self, n: u64) -> (r: Trap<()>)
        ensures
            r is Ok <==> n <= old(self).fuel,
            r is Ok ==> final(self).fuel + n == old(self).fuel,
            r is Err ==> final(self).fuel == old(self).fuel,
            final(self).next_id == old(self).next_id,
            final(self).live == old(self).live,
            final(self).allocation == old(self).allocation,
            final(self).exception_tag == old(self).exception_tag,
            final(self).indexed == old(self).indexed,
    """, method("pub(crate) fn charge(&mut self, n: u64) -> Trap<()>"), """

    fn resize_resolved(&mut self, previous: usize, n: usize, size: u64) -> (r: Trap<u32>)
        requires
            previous <= old(self).live <= 16777216,
            0 < old(self).allocation <= old(self).next_id,
            old(self).indexed == old(self).allocation,
            0 < size, size as int == n as int,
        ensures
            r is Ok <==> (old(self).live - previous + n <= 16777216 &&
                old(self).next_id < 2147483647 && size <= old(self).fuel),
            r is Err ==> final(self).fuel == old(self).fuel,
            r is Err ==> final(self).next_id == old(self).next_id,
            r is Err ==> final(self).live == old(self).live,
            r is Err ==> final(self).indexed == old(self).indexed,
            r is Err ==> final(self).allocation == old(self).allocation,
            r is Err ==> final(self).exception_tag == old(self).exception_tag,
            r is Ok ==> final(self).exception_tag == 0,
            r is Ok ==> final(self).fuel + size == old(self).fuel,
            r is Ok ==> final(self).live == old(self).live - previous + n,
            r is Ok ==> final(self).live <= 16777216,
            r is Ok ==> final(self).next_id == old(self).next_id + 1,
            r is Ok ==> r->Ok_0 == final(self).next_id,
            r is Ok ==> final(self).indexed == r->Ok_0,
            r is Ok ==> final(self).allocation == r->Ok_0,
            r is Ok ==> final(self).indexed > old(self).indexed,
    """, resize(), """
}
}
fn main() {}
""")
