"""Model the guarded reuse of a previously located guest byte range.

The matcher allows only non-mutating, straight-line intervening operations.
Their combined result is an arbitrary successful value or trap, and can
depend on any original memory cell, including the eventual destination.
The normal locate contract and the absence of mutation are premises.
"""
from pathlib import Path
import subprocess
import sys


def require(path, *fragments):
    text = " ".join(Path(path).read_text().split())
    for fragment in fragments:
        if text.count(fragment) != 1:
            raise SystemExit(f"review {path}: {fragment}")


require("src/codegen.rs",
        "let Load(dst, width @ (8 | 16 | 32 | 64), Val::Reg(ptr)) = *insts.first()?",
        "if dst == ptr || dst >= regs || ptr >= regs { return None; }",
        "if !block_locals::in_frame(inst, regs) { return None; }",
        "Store(w, _, Val::Reg(p)) if w == width && p == ptr => return Some(index), "
        "Bin(d, ..) | Cast(d, ..) | Gep(d, ..) | Load(d, ..) if d != ptr => {} _ => break,",
        "store_pos = Some(pos + offset);", "Store(w, v, p) if store_pos == Some(pos) =>")
require("src/runtime.rs",
        'let id = (ptr >> 32) as u32; if readonly_id(id) { return Err("read-only global"); }',
        "Cells::Tracked(b) => &mut b[range], }; match (width, bytes) {")
require("src/saved_location.rs",
        "if readonly_id((ptr >> 32) as u32) {",
        "return Ok((m.load(ptr, (N * 8) as u32)?, None));",
        "let (slot, range) = m.locate(ptr, N)?;",
        'match &m.storage[slot].bytes { Cells::Dense(b) => word[..N].copy_from_slice(&b[range]), Cells::Tracked(b) => { let bytes = &b[range]; for i in 0..N { '
        'word[i] = bytes[i].ok_or("uninitialized byte")?; }',
        "Ok((u64::from_le_bytes(word), Some(slot)))",
        'let index = slot.ok_or("read-only global")?;',
        "let start = ptr as u32 as usize;",
        "m.storage[index] .bytes .write(start..start + N, &value.to_le_bytes()[..N]);")
require("src/runtime.rs",
        "Self::Dense(b) => b[range].copy_from_slice(input),",
        "Self::Tracked(b) => { for (slot, &byte) in b[range].iter_mut().zip(input) { *slot = Some(byte); } }")

queries = []


def query(label, model, difference, answer="unsat"):
    queries.append((label, answer, f"""
(reset)
(set-option :timeout 15000)
{model}
(assert {difference})
(check-sat)
"""))


# loc is the allocation lookup at a given guest ID. Neither the index,
# the extent nor the pointer changes before the store. A new lookup is
# therefore equivalent even if the intervening read hits the same cell.
bounds = """
(declare-const ptr Int)
(declare-const n Int)
(declare-const length Int)
(declare-const index Int)
(declare-const slots Int)
(declare-const cell Int)
(declare-const lane Int)
(declare-fun loc (Int) Int)
(define-fun offset () Int (mod ptr 4294967296))
(define-fun tag () Int (div ptr 4294967296))
(assert (<= 0 ptr 18446744073709551615))
(assert (<= 1 n 8))
(assert (<= (+ offset n) length 16777216))
(assert (= index (loc tag)))
(assert (<= 0 index))
(assert (< index slots))
(define-fun ordinary () Bool
 (and (= cell (loc tag)) (<= offset lane) (< lane (+ offset n))))
(define-fun cached () Bool
 (and (= cell index) (<= (mod ptr 4294967296) lane)
      (< lane (+ (mod ptr 4294967296) n))))
"""
query("range, slot and write footprint", bounds, """
(or (distinct cached ordinary) (>= (+ offset n) 4294967296)
    (< index 0) (>= index slots)
    (and cached (or (< lane 0) (>= lane length))))
""")

# Each positive error number denotes a distinct trap. Stage 1 includes
# the ordinary read-only global bounds check. A writable successful load
# implies the matching store can no longer have a location error.
order = """
(declare-const readonly Bool)
(declare-const located Bool)
(declare-const initialized Bool)
(declare-const middle_error Bool)
(define-fun first () Int
 (ite (not located) 1 (ite (or readonly initialized) 0 2)))
(define-fun reference () Int
 (ite (distinct first 0) first (ite middle_error 3 (ite readonly 4 0))))
(define-fun saved () Bool (and (= first 0) (not readonly)))
(define-fun optimized () Int
 (ite (= first 0) (ite middle_error 3 (ite saved 0 4)) first))
"""
query("trap order and commit", order,
      "(or (distinct optimized reference) (and (= optimized 0) (not saved)))")
query("premature read-only failure", order,
      "(and readonly located middle_error (distinct reference 4))", "sat")

for size in (1, 2, 4, 8):
    # Model each byte as a separate original lane. Compare zero-filled
    # little-endian reconstruction with shifted bytes and each store
    # lane with the corresponding shifted low byte of the new word.
    model = "(declare-const value (_ BitVec 64))\n"
    word = "#x0000000000000000"
    buf = []
    differences = []
    for i in range(size):
        model += f"(declare-const b{i} (_ BitVec 8))\n"
        shift = f"(_ bv{i*8} 64)"
        word = f"(bvor {word} (bvshl ((_ zero_extend 56) b{i}) {shift}))"
        buf.append(f"b{i}")
        store = f"((_ extract {8*i+7} {8*i}) value)"
        differences.append(f"(distinct {store} ((_ extract 7 0) (bvlshr value {shift})))")
    buf.extend(["#x00"] * (8 - size))
    little = buf[-1]
    for byte in reversed(buf[:-1]):
        little = f"(concat {little} {byte})"
    differences.append(f"(distinct {little} {word})")
    query(f"little endian {size}", model, f"(or {' '.join(differences)})")
    if size == 2:
        query("early store visible to alias", model, "(distinct b0 ((_ extract 7 0) value))", "sat")

output = subprocess.check_output([sys.argv[1], "-in"], text=True, timeout=60,
                                 input="".join(q for _, _, q in queries))
for (label, expected, _), actual in zip(queries, output.splitlines(), strict=True):
    if actual != expected:
        raise SystemExit(f"{label}: expected {expected}, got {actual}")
print("Saved locations: six checks passed with two negative controls")
