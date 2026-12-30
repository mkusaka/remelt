"""Extract SSA validation and register admission from the production parser."""

from pathlib import Path
import re


def capture(text, pattern):
    matches = re.findall(pattern, text, re.MULTILINE | re.DOTALL)
    if len(matches) != 1:
        raise SystemExit(f"Review extraction of {pattern}")
    return matches[0]


parser = Path("src/parser.rs").read_text(encoding="utf-8")
dominance = Path("src/dominance.rs").read_text(encoding="utf-8")
ty = capture(parser, r"^(enum Ty \{.*?^\})")
pair = capture(parser, r"^fn address_pair\(from: Ty, to: Ty\) -> bool (\{.*?^\})")
# Only a space change may erase the operation. An address read must
# reach the runtime offset check, including after an address-space cast.
for opcode, guard, message in (
    ("addrspacecast", "!address_pair(from, to)",
     "expected distinct compatible pointer address spaces"),
    ("ptrtoaddr", "!matches!(from, Ty::Ptr | Ty::Addr1) || to != Ty::Int(64)",
     "expected flat pointer and i64 address index"),
):
    arm = capture(parser, rf'^            "{opcode}" => \{{\n(.*?)^            \}}$')
    lowered = '"bitcast"' if opcode == "addrspacecast" else "op"
    expected = f"""let (from, x) = self.typed(&mut c)?;
        c.expect("to")?;
        let to = c.ty()?;
        if {guard} {{
            return Err("{message}".into());
        }}
        Inst::Cast(self.define(dst, to)?, {lowered}.into(), 64, x, 64)"""
    statements = [line.strip() for line in arm.splitlines() if not line.strip().startswith("//")]
    if statements != [line.strip() for line in expected.splitlines()]:
        raise SystemExit(f"Review the {opcode} guard and representation")
use = capture(parser, r"^(struct Use \{.*?^\})")
definitions = capture(parser, r"^    (defs: Vec<[^\n]+,)$")
clock = capture(dominance, r"^pub\(crate\) (struct Dominance \{.*?^\})")
interval = capture(dominance, r"pub fn dominates\(&self, a: usize, b: usize\) -> bool (\{.*?^    \})")
temp = capture(parser, r"fn temp_reg\(&mut self\) -> Parsed<usize> (\{.*?^    \})")
checks = capture(parser, r"^        for u in self.uses \{(.*?)^        \}\n        let sig =")
# The proof focuses on a single iteration. Replace formatting by the
# static diagnostic and model continue as a successful validation.
checks, formatted = re.subn(r'format!\("line \{\}: ([^"]+)", u.line\)', r'"\1"', checks)
if formatted != 2 or checks.count("continue;") != 1:
    raise SystemExit("Review the register validation branches")
checks = checks.replace("continue;", "return Ok(());")
temp = temp.replace('"lowering exceeds register budget".into()', '"lowering exceeds register budget"')
print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;
verus! {
type Parsed<T> = Result<T, &'static str>;
#[derive(PartialEq, Eq, Structural, Clone, Copy)]
""" + ty + "\n" + use + "\n" + clock + """
struct Decoder {
    """ + definitions + """
    body: Body,
}
struct Body { sig: Signature }
struct Signature { args: Vec<()> }

impl Dominance {
    fn dominates(&self, a: usize, b: usize) -> (yes: bool)
        requires a < self.enter.len(), b < self.enter.len(), a < self.end.len(),
        ensures yes == (self.enter@[a as int] <= self.enter@[b as int] < self.end@[a as int]),
    """ + interval + """
}

impl Decoder {
    fn temp_reg(&mut self) -> (r: Parsed<usize>)
        ensures r is Ok <==> old(self).defs.len() < 16384,
                r is Ok ==> r->Ok_0 == old(self).defs.len(),
                r is Ok ==> final(self).defs@ == old(self).defs@.push(None),
                r is Err ==> final(self).defs@ == old(self).defs@,
                final(self).body == old(self).body,
    """ + temp + """

    fn validate(&self, u: Use, dom: &Dominance) -> (r: Parsed<()>)
        requires u.reg < self.defs.len(),
                 u.block < dom.enter.len(),
                 dom.enter.len() == dom.end.len(),
                 self.defs@[u.reg as int] is Some ==>
                    self.defs@[u.reg as int]->Some_0.1 < dom.enter.len(),
        ensures r is Ok <==> match self.defs@[u.reg as int] {
            None => false,
            Some((t,b,p)) => t == u.ty && (u.reg < self.body.sig.args.len() ||
                if b == u.block { p < u.pos }
                else { dom.enter@[b as int] <= dom.enter@[u.block as int] < dom.end@[b as int] })
        },
    {
""" + checks + """
        Ok(())
    }
}

fn address_pair(from: Ty, to: Ty) -> (valid: bool)
    ensures valid <==> from != to &&
            (from == Ty::Ptr || from == Ty::Addr1) &&
            (to == Ty::Ptr || to == Ty::Addr1),
""" + pair + """
}
fn main() {}
""")
