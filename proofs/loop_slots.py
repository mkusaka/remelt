"""Induction over pointwise updates in a loop with delayed frame writes.

The selected slots are a fixed set throughout the loop. The existing
parallel-PHI model supplies the staged values. Here we assume correctly
routed operands and unmodified operation order and check the snapshot,
ordinary steps, a simultaneous permutation, branch and exit behavior.
"""
from pathlib import Path
import subprocess
import sys


def require(source, *fragments):
    s = " ".join(Path(source).read_text().split())
    for fragment in fragments:
        if s.count(fragment) != 1:
            raise SystemExit(f"review {source}: {fragment}")


require("src/block_locals.rs",
        "if phis == 0 || !super::tuple_shape(&head[..phis])",
        "if !in_frame(inst, locals.len())",
        "locals[d] == Binding::Frame && !slots.contains(&d)",
        "for &d in &slots { locals[d] = Binding::Loop; }",
        'Some(Binding::Loop) => return format!("_l{i}"),',
        'Some(Binding::Loop) => format!("_l{d}"),')
require("src/codegen.rs",
        'writeln!(s, "let mut _l{d}=r[{d}];").unwrap();',
        'writeln!(s, "r[{d}]=_l{d};").unwrap(); locals[d] = block_locals::Binding::Frame;',
        'write!(s, "{},", block_locals::destination(*dst, locals)).unwrap();',
        'write!(s, "{},", block_locals::source(edges[i].1, locals)).unwrap();')

require("src/block_locals.rs",
        "if locals[pointer] != Binding::Temporary",
        "Gep(d, Val::Reg(base), ..) if d == pointer && locals[base] == Binding::Frame")
require("src/codegen.rs",
        "sites = block_locals::loop_loads(&f.blocks[block + 1], &locals);",
        "m.locate(r[{base}] & 0xffff_ffff_0000_0000,0).ok().map(|x|x.0)",
        "if tail && let Some(&(_,base)) = sites.iter().find(|&&(i,_)| i==pos)")
require("src/codegen.rs",
        "if tail && !sites.is_empty() && locals[ptr] == block_locals::Binding::Loop",
        "matches!(insts[i], Load(_,width,_) if width == w)",
        "loop_load::<{}>(m,{addr},_base{base}.filter(|_| {addr} >> 32 == r[{base}] >> 32))?.0;")
require("src/loop_load.rs",
        "let Some(slot) = hint else { return read_for_update::<N>(m, ptr); };",
        'let start = ptr as u32 as usize; let end = start.checked_add(N).ok_or("out of bounds")?;',
        'if end > m.storage[slot].bytes.len() { return Err("out of bounds"); }',
        "read_location::<N>(m, slot, start..end)")
require("src/saved_location.rs", "read_location::<N>(m, slot, range)")

model = """
(set-logic QF_UFLIA)
(declare-const i Int)
(declare-const d Int)
(declare-const a Int)
(declare-const b Int)
(declare-const v Int)
(declare-const fuel Int)
(declare-const cost Int)
(declare-fun cached (Int) Bool)
(declare-fun entry (Int) Int)
(declare-fun full (Int) Int)
(declare-fun frame (Int) Int)
(declare-fun slot (Int) Int)
(define-fun view ((r Int)) Int (ite (cached r) (slot r) (frame r)))
(define-fun eq-at ((r Int)) Bool (and (= (view r) (full r))
    (=> (cached r) (= (frame r) (entry r)))))
; An arbitrary committed write. A skipped write leaves both sides unchanged.
(define-fun next-frame () Int (ite (and (= i d) (not (cached d))) v (frame i)))
(define-fun next-slot () Int (ite (and (= i d) (cached d)) v (slot i)))
(define-fun next-full () Int (ite (= i d) v (full i)))
; The written slot may itself be a PHI operand. Both RHS values must
; come from the pre-commit view, even when two registers are exchanged.
(define-fun phi-ref () Int (ite (= i a) (full b) (ite (= i b) (full a) (full i))))
(define-fun phi-slot () Int (ite (= i a) (view b) (ite (= i b) (view a) (slot i))))
(declare-fun transfer (Int Int) Int)
(declare-fun failed (Int Int) Bool)
; A successful GEP packs its signed 32-bit offset under the original ID.
; The matched pair cannot change the allocation layout. An arbitrary
; current read abstracts the shared byte decoder, including prior writes.
(declare-const base Int)
(declare-const offset Int)
(declare-const size Int)
(declare-const width Int)
(declare-const used Bool)
(declare-fun lookup (Int) Int)
(declare-fun current-read (Int Int) Int)
(define-fun tag () Int (div base 4294967296))
(define-fun start () Int (mod offset 4294967296))
(define-fun addr () Int (+ (* tag 4294967296) start))
(define-fun hint () Int (lookup tag))
(define-fun actual () Int (lookup (div addr 4294967296)))
(define-fun valid () Bool
 (and (<= 0 base 18446744073709551615) (<= -2147483648 offset 2147483647)
      (<= 1 width 8) (<= 0 size 16777216)))
(define-fun fits () Bool (<= (+ start width) size))
(define-fun fast-fits () Bool (and (< (+ start width) 4294967296) fits))
(define-fun ordinary () Int
 (ite fits (current-read actual (mod addr 4294967296)) -1))
(define-fun fast () Int
 (ite fast-fits (current-read hint start) -1))
; The rolling pointer can have any tag and offset, independently of the
; probed register. Use the current load's extent and bytes after a hit.
; Failed or mismatched probes take the unchanged ordinary read path.
(declare-const peer Int)
(define-fun peer-tag () Int (div peer 4294967296))
(define-fun candidate () Int (lookup peer-tag))
(define-fun hit () Bool (and (>= candidate 0) (= peer-tag (div addr 4294967296))))
(define-fun peer-fast () Int (ite fast-fits (current-read candidate start) -1))
(define-fun guarded () Int (ite hit peer-fast ordinary))
(define-fun pair-valid () Bool (and valid (<= 0 peer 18446744073709551615)))
"""


def check(name, condition, property_, answer="unsat"):
    cases.append((name, answer,
                  f"(push) (assert {condition}) (assert (not {property_})) (check-sat) (pop)"))


cases = []
check("entry either side",
      "(and (= (frame i) (entry i)) (= (full i) (entry i)) "
      "(=> (cached i) (= (slot i) (entry i))))", "(eq-at i)")
check("write induction", "(eq-at i)",
      "(and (= next-full (ite (cached i) next-slot next-frame)) "
      "(=> (cached i) (= next-frame (entry i))))")
check("simultaneous PHI", "(and (eq-at i) (eq-at a) (eq-at b) (distinct a b) (cached a) (cached b))",
      "(= phi-ref (ite (cached i) phi-slot (frame i)))")
check("effects and traps", "(and (eq-at a) (eq-at b))",
      "(and (= (failed (view a) (view b)) (failed (full a) (full b))) "
      "(= (transfer (view a) (view b)) (transfer (full a) (full b))))")
check("edge selection and charge", "(and (eq-at i) (>= fuel 0) (> cost 0))",
      "(= (ite (< fuel cost) -1 (ite (= (view i) 0) 0 1)) "
      "(ite (>= fuel cost) (ite (= (full i) 0) 0 1) -1))")
check("normal exit", "(eq-at i)", "(= (full i) (ite (cached i) (slot i) (frame i)))")
check("missing writeback", "(and (eq-at i) (= i d) (cached i))", "(= next-frame next-full)", "sat")
check("sequential swap", "(and (eq-at a) (eq-at b) (distinct a b) (cached a) (cached b) (= i b))",
      "(= phi-ref (view b))", "sat")
check("GEP allocation and offset", "valid",
      "(and (= actual hint) (= start (mod addr 4294967296)))")
check("current range and bytes", "(and valid (>= hint 0))", "(and (= fast-fits fits) (= fast ordinary))")
check("deferred invalid probe", "(and valid (< hint 0))",
      "(= (ite used ordinary 0) (ite used (ite (< hint 0) ordinary fast) 0))")
check("changed allocation", "(and valid fits (>= hint 0))",
      "(= (current-read (lookup (+ tag 1)) start) ordinary)", "sat")
check("stale extent", "(and valid (>= hint 0) (not fits))", "(= (current-read hint start) ordinary)", "sat")
check("rolling pointer hit", "(and pair-valid hit)",
      "(and (= actual candidate) (= guarded ordinary))")
check("rolling pointer fallback", "(and pair-valid (not hit))", "(= guarded ordinary)")
check("unchecked allocation reuse", "(and pair-valid (>= candidate 0) fits)",
      "(= peer-fast ordinary)", "sat")
check("using the peer offset", "(and pair-valid hit fits)",
      "(= (current-read candidate (mod peer 4294967296)) ordinary)", "sat")
# Induct over joined blocks. A state identifies registers, predecessor,
# memory, fuel and any trap. The PC of a failed transition lies outside
# the function. Model each block as an arbitrary deterministic effect.
require("src/codegen.rs",
        "if to != from + 1 && let Some(slot) = external.get_mut(to) { *slot = true;",
        "Br(to) | RaiseTo(_, _, to) => mark(to)",
        "Cond(_, a, b) | Invoke(_, _, _, a, b) => { mark(a); mark(b);",
        "&& joined < 3 && !(block + 1).is_multiple_of(GROUP)",
        "&& entries.get(block + 1) == Some(&false) && forward_edge(&f.blocks, block)",
        "local_edge(&blocks[block], next) && local_edge(body, *to)",
        'if matches!(insts.last(), Some(Inst::Cond(..))) { writeln!(s, "if fr.pc.1 != {} {{ continue; }}", block + 1)')
model += """
(declare-const state Int)
(declare-const block Int)
(declare-const source Int)
(declare-const dest Int)
(declare-const marked Bool)
(declare-fun pc (Int) Int)
(declare-fun effect (Int Int) Int)
(define-fun dispatch ((s Int)) Int (effect (pc s) s))
(define-fun next () Int (+ block 1))
(define-fun after () Int (dispatch state))
(define-fun joined () Int (effect next after))
(define-fun enters () Bool (= (pc after) next))
(define-fun updated () Bool (or marked (and (= dest next) (distinct dest (+ source 1)))))
(define-fun normal () Int (ite enters (dispatch after) after))
"""
# A missing mark after scanning an arbitrary prefix excludes every
# incoming edge in that prefix except one from the preceding block.
check("single predecessor", "(and (= dest next) (not updated))",
      "(and (not marked) (= source block))")
check("unconditional forward step", "enters", "(= joined normal)")
check("conditional forward step", "true", "(= (ite enters joined after) normal)")
check("ignored external edge", "(and (= dest next) (not marked))", "(= source block)", "sat")
check("lost earlier mark", "(and marked (= dest next) (= source block))",
      "(= updated (distinct dest (+ source 1)))", "sat")
check("ignored side exit", "(not enters)", "(= joined normal)", "sat")
out = subprocess.check_output([sys.argv[1], "-in"], text=True, timeout=60,
                              input=model + "\n".join(query for _, _, query in cases))
for (name, expected, _), actual in zip(cases, out.splitlines(), strict=True):
    if actual != expected:
        raise SystemExit(f"{name}: expected {expected}, got {actual}")
print("Loop snapshots: fourteen checks and nine negative controls passed")
