"""Check ownership decisions and extract read-only guest byte ranges for Verus."""
from pathlib import Path
import re

runtime = Path("src/runtime.rs").read_text(encoding="utf-8")
# The accompanying global_index model abstracts names as equality keys.
# Guard the parser decisions and the per-machine materialization that give
# those keys meaning in the actual implementation.
parser = Path("src/parser.rs").read_text()
interpreter = Path("src/interpreter.rs").read_text()
codegen = Path("src/codegen.rs").read_text()


def check(source, fragment):
    if " ".join(source.split()).count(" ".join(fragment.split())) != 1:
        raise SystemExit(f"Review guest ownership: {fragment.strip()}")


check(parser, """
    pub fn parse(input: &str) -> Parsed<Module> {
        parse_with_guest_globals(input, &[])
    }
""")
check(parser, """
    if symbols.len() > 1024 {
        return Err("too many guest globals".into());
    }
    let mut guest = std::collections::BTreeSet::new();
    for &name in symbols {
        if name.is_empty() || !guest.insert(name) {
            return Err("empty or duplicate guest global".into());
        }
    }
""")
check(parser, """
    let name = c.name('@')?;
    c.expect("=")?;
    let local = c.take("private") || c.take("internal");
    let owned = guest.remove(name);
    if owned && local {
        return Err("guest global must have external linkage".into());
    }
    if owned {
        c.take("dso_local");
    } else if !local {
        c.expect("dso_local")?;
    }
    if !c.take("unnamed_addr") {
        c.take("local_unnamed_addr");
    }
    let writable = (local || owned) && c.take("global");
    if owned && !writable {
        return Err("expected a writable definition for guest global".into());
    }
    if !writable {
        c.expect("constant")?;
    }
    Ok((name, c, writable))
""")
check(parser, """
    let mut counts = [0usize; 2];
    for (n, line) in global_lines {
        let (name, c, mutable) =
            global_header(line, &mut guest).map_err(|e| format!("line {n}: global: {e}"))?;
        let next = &mut counts[usize::from(mutable)];
        let index = *next + if mutable { 0x4000_0000 } else { 0 };
        *next += 1;
        if global_ids.insert(name, index).is_some() {
            return Err(format!("line {n}: duplicate global"));
        }
        initializers.push((n, c, mutable));
    }
    if let Some(name) = guest.first() {
        return Err(format!("missing guest global definition: {name}"));
    }
""")
check(parser, "symbols: &global_ids,")
check(parser, """
    if global_lines.len() >= 1024 {
        return Err(format!("line {n}: too many globals"));
    }
    global_lines.push((n, line));
""")
check(parser, "if mutable { writable.push(data) } else { globals.push(data) }")
check(interpreter, """
    for (i, bytes) in module.writable.iter().enumerate() {
        m.install_writable(i as u32, bytes)?;
    }
""")
check(interpreter, "Self { module, session: Session::new(), }")
check(codegen, """
    for (slot, bytes) in module.globals.iter().map(|x| (None, x)).chain(
        module .writable .iter() .enumerate() .map(|(i, x)| (Some(i), x)),
    ) {
""")
check(codegen, r'if let Some(i) = slot { write!(s, "m.install_writable({i},b\"").unwrap();')
check(runtime, "let id = 0xc000_0000u32.checked_add(slot).ok_or(\"global id limit\")?;")
check(runtime, """
    self.heap.insert(id, self.storage.len());
    self.storage.push(Allocation {
        id,
        exception_tag: 0,
        bytes: data.iter().copied().map(Some).collect(),
    });
""")

constant = "const GLOBAL_BASE: u32 = 0x8000_0000;"
signature = "    fn global_slice(globals: &[Box<[u8]>], ptr: u64, n: usize) -> Trap<&[u8]> {"
if runtime.count(signature) != 1 or runtime.splitlines().count(constant) != 1:
    raise SystemExit("Review global_slice and GLOBAL_BASE")
body, end, _ = runtime.split(signature, 1)[1].partition("\n    }")
if not end:
    raise SystemExit("Review global_slice body")
# Only annotate the closure. Retain its original expression, which Verus
# independently checks against this contract before using it in and_then.
closure = re.compile(r"\.and_then\(\|tail\| ([^\n]+)\)$", re.MULTILINE)
body, count = closure.subn(
    r""".and_then(|tail: &[u8]| -> (result: Option<&[u8]>)
                ensures
                    result is Some <==> n <= tail.len(),
                    result is Some ==> result->Some_0@ == tail@.subrange(0, n as int),
                { \1 })""",
    body,
)
if count != 1:
    raise SystemExit("Review the global_slice closure")
print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {
type Trap<T> = Result<T, &'static str>;
""" + constant + """
spec fn slot(ptr: u64) -> int {
    ((ptr >> 32) as u32) as int - GLOBAL_BASE
}
spec fn offset_of(ptr: u64) -> int {
    (ptr as u32) as int
}
fn global_slice(globals: &[Box<[u8]>], ptr: u64, n: usize) -> (r: Trap<&[u8]>)
    ensures
        r is Ok <==> (0 <= slot(ptr) < globals.len()
          && offset_of(ptr) + n <= globals@[slot(ptr)].len()),
        r is Ok ==> r->Ok_0.len() == n,
        r is Ok ==> r->Ok_0@ == globals@[slot(ptr)]@.subrange(offset_of(ptr),offset_of(ptr)+n),
    {
""" + body + """
    }
}
fn main() {}
""")
