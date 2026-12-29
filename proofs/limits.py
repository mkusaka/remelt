"""Verify the production admission check using the two vector lengths it reads."""
from pathlib import Path

source = Path("src/runtime.rs").read_text()
start = "    fn check_allocation(&self, n: usize) -> Trap<()> {"
if source.count(start) != 1:
    raise SystemExit("Review the allocation guard")
body, end, _ = source.split(start)[1].partition("\n    }")
if not end:
    raise SystemExit("Missing allocation guard boundary")

print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;
verus! {
type Trap<T> = Result<T, &'static str>;
""")
for name in ["MEMORY_LIMIT", "ALLOCATION_LIMIT"]:
    [definition] = [line for line in source.splitlines() if line.startswith("const " + name + ":")]
    print(definition)
print("""
struct Machine {
    live: usize,
    storage: Vec<()>,
    globals: Vec<()>,
}
impl Machine {
    fn check_allocation(&self, n: usize) -> (r: Trap<()>)
        requires self.live <= 16777216,
                 self.storage.len() + self.globals.len() <= 65536,
        ensures r is Ok <==> (self.live + n <= 16777216 &&
                         self.storage.len() + self.globals.len() + 1 <= 65536),
                r is Ok ==> self.live + n <= usize::MAX,
    {""", body, end, """
}
}
fn main() {}
""")
