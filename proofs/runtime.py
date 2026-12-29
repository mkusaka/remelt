"""Extract the checked fuel and allocation-ID methods into a Verus unit."""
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

# The output names the return values for contracts and projects Machine
# onto the only two fields referenced by these unmodified method bodies.
print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {
type Trap<T> = Result<T, &'static str>;
""", constants[0], """
struct Machine { fuel: u64, next_id: u32 }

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
    """, method("pub(crate) fn charge(&mut self, n: u64) -> Trap<()>"), """
}
}
fn main() {}
""")
