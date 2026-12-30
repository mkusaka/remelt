"""Verify the runtime's exact post-resolution range checks with Verus."""
from pathlib import Path

runtime = Path("src/runtime.rs").read_text(encoding="utf-8")


def extract(start, stop, source):
    if source.count(start) != 1:
        raise SystemExit(f"Review extraction of {start}")
    _, _, rest = source.partition(start)
    body, boundary, _ = rest.partition(stop)
    if not boundary:
        raise SystemExit(f"Review boundary {stop}")
    return start + body


cells = extract("enum Cells {", "\n}", runtime) + "\n}"
length = extract("    fn len(&self) -> usize {", "\n    }", runtime) + "\n    }"
length = length.replace("-> usize {", "-> (n:usize) ensures n == self.length() {")
allocation = extract("struct Allocation {", "\n}", runtime) + "\n}"
machine = extract("pub(crate) struct Machine {", "\n}", runtime)
if machine.count("    storage: Vec<Allocation>,") != 1:
    raise SystemExit("Review the runtime storage layout")

locate = extract(
    "    fn locate(&self, ptr: u64, n: usize) -> Trap<(usize, std::ops::Range<usize>)> {",
    "\n    }",
    runtime,
)
offset = extract("        let offset =", "\n        let index =", locate)
dense = extract("        let index = (id as usize).wrapping_sub(1);", "\n        } else {", locate)
if not dense.endswith("\n            index"):
    raise SystemExit("Review the direct slot selection")
resolved = locate.partition("\n        };\n")
if not resolved[1] or locate.count("\n        };\n") != 1:
    raise SystemExit("Review the index resolution boundary")

print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {
type Trap<T> = Result<T, &'static str>;
""" + cells + """
impl Cells {
    spec fn length(&self) -> int {
        match self {
            Self::Dense(b) => b.len() as int,
            Self::Tracked(b) => b.len() as int,
        }
    }
""" + length + """
}
""" + allocation + """
struct Machine { storage: Vec<Allocation> }

impl Machine {
    // The stack and heap maps supply the fallback index (or a sentinel
    // such as storage.len() on lookup failure). A live ID has a unique slot.
    // Even a stale, null or compacted ID must agree with fallback.
    fn direct_slot(&self, id:u32, fallback:usize) -> (r:usize)
        requires forall|i:int| 0 <= i < self.storage.len() &&
            #[trigger] self.storage@[i].id == id ==> i == fallback,
        ensures r == fallback,
    {
""" + dense + """
        } else { fallback };
        index
    }

    fn locate_resolved(&self, ptr: u64, n: usize, index: usize)
        -> (r: Trap<(usize, std::ops::Range<usize>)>)
        requires index < self.storage.len(),
        ensures
            r is Ok <==> (ptr as u32) as int + n <= self.storage@[index as int].bytes.length(),
            r is Ok ==> r->Ok_0.0 == index,
            r is Ok ==> r->Ok_0.1.start == (ptr as u32) as usize,
            r is Ok ==> r->Ok_0.1.end == (ptr as u32) as int + n,
            r is Ok ==> r->Ok_0.1.start <= r->Ok_0.1.end,
            r is Ok ==> r->Ok_0.1.end - r->Ok_0.1.start == n,
            (ptr as u32) as int + n > usize::MAX ==> r is Err,
            r is Ok ==> r->Ok_0.1.end <= self.storage@[index as int].bytes.length(),
    {
""" + offset + "\n" + resolved[2] + """
    }
}
}
fn main() {}
""")
