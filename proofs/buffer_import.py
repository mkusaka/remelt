"""Check the general and leaf buffer import up to the argument adapter."""
from pathlib import Path
import re
import subprocess
import sys


def compact(s):
    return "".join(s.split())


def method(source, name):
    body, = re.findall(r"^    (?:pub\(crate\) )?fn " + name +
                       r"\(.*?\) -> [^\n]+? \{\n(.*?)^    \}", source, re.S | re.M)
    return compact(body)


def expect(actual, expected, label):
    if compact(actual) != compact(expected):
        raise ValueError(f"review buffer import: {label}")


def extract(runtime, leaf, adapter):
    # Require the entire path from argument admission through the first
    # allocation. The execute call and copy-out have separate contracts.
    argc, = re.findall(r"if args\.len\(\) >= (\d+) \{", adapter)
    before, _ = adapter.split("let result = buffer_arguments::<16>(ptr, args,")
    expect(before.split(") -> Trap<u64> {")[1], """
        if args.len() >= LIMIT { return Err("argument count"); }
        let mut machine = Machine::new(fuel);
        let size = bytes.len() as u64;
        machine.charge(size)?;
        let ptr = machine.alloc_buffer(bytes)?;
    """.replace("LIMIT", argc), "argument and fuel precedence")
    for source in (runtime, leaf):
        expect(method(source, "charge"), """
            self.fuel = self.fuel.checked_sub(n).ok_or("out of fuel")?;
            Ok(())
        """, "charge")
    expect(method(runtime, "new"), """
        Self {installed:false, exception:None, fuel, next_id:0, storage:Vec::new(),
              stack:Vec::new(), heap:std::collections::BTreeMap::new(),
              globals:Vec::new(), live:0,}
    """, "fresh runtime")
    expect(method(leaf, "new"), """
        Self {installed:false, fuel, next_id:0, depth:0,
              slots:[(0,[None;8]);STACK_SLOTS], buffer:None,}
    """, "fresh leaf")
    mb, = re.findall(r"const MEMORY_LIMIT: usize = (\d+) \* 1024 \* 1024;", runtime)
    count, = re.findall(r"const ALLOCATION_LIMIT: usize = (\d+);", runtime)
    base, = re.findall(r"const GLOBAL_BASE: u32 = (0x[0-9a-f_]+);", runtime)
    expect(method(runtime, "check_allocation"), """
        if n > MEMORY_LIMIT - self.live || self.storage.len() + self.globals.len() >= ALLOCATION_LIMIT
            { return Err("memory limit"); }
        Ok(())
    """, "size and count")
    expect(method(runtime, "new_id"), """
        if self.next_id >= GLOBAL_BASE - 1 { return Err("allocation id limit"); }
        Ok(self.next_id + 1)
    """, "fresh ID")
    expect(method(runtime, "allocate"), """
        let n = usize::try_from(size).map_err(|_| "allocation size")?;
        self.check_allocation(n)?;
        let id = self.new_id()?;
        if heap { self.charge(size)?; }
        self.next_id = id;
        self.live += n;
        let index = self.storage.len();
        if heap { self.heap.insert(id,index); } else { self.stack.push((id,index)); }
        self.storage.push(Allocation { id, exception_tag:0, bytes:initialize(n), });
        Ok(u64::from(id) << 32)
    """, "allocation order")
    expect(method(runtime, "alloc_buffer"), """
        self.allocate(input.len() as u64, false, |_| Cells::Dense(input.to_vec()))
    """, "stack import")
    expect(method(runtime, "tracked"), """
        if let Self::Dense(b) = self {
            *self = Self::Tracked(b.iter().copied().map(Some).collect());
        }
        match self {
            Self::Tracked(b) => Ok(b),
            Self::Dense(_) => Err("invalid allocation"),
        }
    """, "lossless conversion")
    expect(method(leaf, "alloc_buffer"), """
        if input.len() > MEMORY_LIMIT { return Err("memory limit"); }
        self.next_id = 1;
        self.buffer = Some(input.iter().copied().map(Some).collect());
        Ok(1u64 << 32)
    """, "leaf import")
    return int(argc), int(mb) * 1024 * 1024, int(count), int(base, 16)


def queries(argc, memory, limit, base):
    # Status 0 succeeds. 1, 2, 3 and 4 represent argument, fuel, memory
    # and ID errors. Integer arithmetic plus explicit bounds rules out wrap.
    common = f"""(set-logic QF_UFLIA)
(declare-const n Int)
(declare-const args Int)
(declare-const fuel Int)
(declare-const live Int)
(declare-const storage Int)
(declare-const globals Int)
(declare-const last Int)
(assert (and (<= 0 n) (< n 18446744073709551616)
             (<= 0 args) (< args 18446744073709551616)
             (<= 0 fuel) (< fuel 18446744073709551616)
             (<= 0 live 16777216) (<= 0 storage) (<= 0 globals)
             (<= (+ storage globals) 65536) (<= 0 last 2147483647)))
(define-fun allocation ((bytes Int) (objects Int) (id Int)) Int
  (ite (or (> n (- {memory} bytes)) (>= objects {limit})) 3
       (ite (>= id (- {base} 1)) 4 0)))
(define-fun general () Int (allocation live (+ storage globals) last))
(define-fun enter ((status Int)) Int
  (ite (>= args {argc}) 1 (ite (< fuel n) 2 status)))
(define-fun leaf () Int (enter (ite (> n {memory}) 3 0)))
(define-fun full () Int (enter (allocation 0 0 0)))
(define-fun remaining () Int
  (ite (or (>= args {argc}) (< fuel n)) fuel (- fuel n)))
(define-fun token ((id Int)) Int (* (+ id 1) 4294967296))
"""
    # Independent specifications use inclusive bounds and widened sums.
    entry = """(define-fun expected () Int
  (ite (<= args 65535) (ite (<= n fuel) (ite (<= n 16777216) 0 3) 2) 1))
(assert (or (distinct full expected) (distinct leaf expected)
            (distinct remaining (ite (or (= expected 0) (= expected 3)) (- fuel n) fuel))
            (and (= full 0) (or (distinct (token 0) 4294967296) (> (+ args 1) 65536)))))"""
    allocation = """(assert (or
  (distinct general (ite (or (> (+ live n) 16777216) (> (+ storage globals 1) 65536))
                       3 (ite (> (+ last 1) 2147483647) 4 0)))
  (and (= general 0) (or (> (+ live n) 16777216) (> (+ storage globals 1) 65536)
                         (<= (token last) 0) (>= (token last) 9223372036854775808)))))"""
    # Both iter().copied().map(Some).collect() expressions append a present
    # byte. Encode None as 0, Some(b) as b+1. The old scheme allocated
    # n absent cells and wrote each byte in order. Compare arbitrary lanes.
    prefix = """(declare-fun input (Int) Int)
(declare-const i Int)
(declare-const k Int)
(assert (= general 0))
(assert (and (<= 0 i) (< i n) (<= 0 k) (< k n) (<= 0 (input i) 255)))
(define-fun old ((length Int)) Int (ite (< i length) (+ (input i) 1) 0))
(define-fun append () Int (ite (= i k) (+ (input k) 1) (old k)))
(assert (or (distinct (old 0) 0) (distinct append (old (+ k 1)))
            (> (+ k 1) n) (= (old n) 0) (distinct (- (old n) 1) (input i))))"""
    return [
        common + entry, common + allocation, common + prefix,
        common.replace(f"(>= args {argc})", f"(> args {argc})") + entry,
        common.replace("(< fuel n)", "(<= fuel n)") + entry,
        common.replace("(ite (< fuel n) 2 status)", "(ite (= status 3) 3 (ite (< fuel n) 2 status))") + entry,
        common.replace(f"(> n {memory})", f"(>= n {memory})") + entry,
        common.replace(f"(>= objects {limit})", f"(> objects {limit})") + allocation,
        common.replace("(>= id", "(> id") + allocation,
        common + prefix.replace("(input k)", "(input (+ k 1))"),
        common + prefix.replace("(+ (input k) 1)", "0"),
    ]


def copy_checks(runtime):
    """Check one arbitrary destination cell after a cross-allocation copy.

    Cells use zero for absence and byte + 1 otherwise. Resolution, valid
    bounds and disjoint allocations are premises. The source is unchanged.
    """
    # Derive the source check and model from the same list of widths.
    widths = (1, 2, 4, 8)
    arms = ["[Some(a)] => out[0] = *a,"]
    for width in widths[1:]:
        names = "abcdefgh"[:width]
        pattern = ", ".join(f"Some({x})" for x in names) + ("," if width == 8 else "")
        fields = ", ".join(f"*{x}" for x in names)
        body = f"out.copy_from_slice(&[{fields}])"
        arms.append(f"[{pattern}] => " + (body + "," if width == 2 else "{ " + body + "; }"))
    fragments = [
        """match &from.bytes {
            Cells::Dense(b) => to.bytes.write(dst, &b[source]),
            Cells::Tracked(b) => {
                let input = &b[source];
                if let Cells::Dense(bytes) = &mut to.bytes {
                    let out = &mut bytes[dst.clone()];
                    match input {
                        ARMS
                        _ => to.bytes.tracked()?[dst].copy_from_slice(input),
                    }
                } else {
                    to.bytes.tracked()?[dst].copy_from_slice(input);
                }
            }
        }""".replace("ARMS", "".join(arms)),
        """match self {
            Self::Dense(b) => b[range].copy_from_slice(input),
            Self::Tracked(b) => {
                for (slot, &byte) in b[range].iter_mut().zip(input) {
                    *slot = Some(byte);
                }
            }
        }""",
        """match &mut self.storage[index].bytes {
            Cells::Dense(b) => b[range].fill(byte as u8),
            Cells::Tracked(b) => b[range].fill(Some(byte as u8)),
        }""",
        """let (index, range) = self.locate(ptr, n)?;
        Ok(match &self.storage[index].bytes {
            Cells::Dense(b) => Some(&b[range]),
            Cells::Tracked(_) => None,
        })""",
    ]
    for fragment in fragments:
        if compact(runtime).count(compact(fragment)) != 1:
            raise ValueError(f"review cell representation: {fragment}")
    check = """(set-logic QF_UFLIA)
(declare-const s Int)
(declare-const d Int)
(declare-const n Int)
(declare-const i Int)
(declare-const src_dense Bool)
(declare-const dst_dense Bool)
(declare-fun raw (Int) Int)
(declare-fun tracked (Int) Int)
(declare-const old_byte Int)
(declare-const old_cell Int)
(define-fun j () Int (+ s (- i d)))
(assert (and (<= 0 s) (<= 0 d) (<= 0 n) (<= 0 i)
             (<= 0 (raw j) 255) (<= 0 (tracked j) 256)
             (<= 0 old_byte 255) (<= 0 old_cell 256)))
(define-fun before () Int (ite dst_dense (+ 1 old_byte) old_cell))
(define-fun inside () Bool (and (<= d i) (< i (+ d n))))
(define-fun dense_write () Int (+ 1 (ite inside (raw j) old_byte)))
(define-fun tracked_write () Int
  (ite inside (ite src_dense (+ 1 (raw j)) (tracked j)) before))
(define-fun scalar () Bool (or SCALAR_GUARDS))
(define-fun unpacked () Int (ite (= (tracked j) 0) 0 (- (tracked j) 1)))
(define-fun scalar_write () Int (+ 1 (ite inside unpacked old_byte)))
(define-fun after () Int
  (ite (and dst_dense src_dense) dense_write
       (ite (and dst_dense scalar) scalar_write tracked_write)))
(define-fun expected () Int
  (ite (and (<= 0 (- i d)) (< (- i d) n))
       (ite src_dense (+ 1 (raw j)) (tracked j)) before))
(assert (distinct after expected))
"""
    guards = []
    for width in widths:
        present = " ".join(f"(> (tracked (+ s {k})) 0)" for k in range(width))
        guards.append(f"(and (= n {width}) {present})")
    check = check.replace("SCALAR_GUARDS", " ".join(guards))
    return [check,
            check.replace("(> (tracked (+ s 7)) 0)", "true"),
            check.replace("inside (raw j) old_byte", "inside (raw (+ j 1)) old_byte"),
            check.replace(
                "(tracked j)) before))", "(ite (= (tracked j) 0) 1 (tracked j))) before))", 1)]


def promotion(runtime):
    """Check source coordinates and optional cells on a complete transfer."""
    fragment = """let (to, from) = if d < s {
        let (left, right) = self.storage.split_at_mut(s);
        (&mut left[d], &mut right[0])
    } else {
        let (left, right) = self.storage.split_at_mut(d);
        (&mut right[0], &mut left[s])
    };
    if (9..=256).contains(&n)
        && matches!(to.bytes, Cells::Dense(_))
        && let Cells::Tracked(cells) = &from.bytes
        && n == cells.len()
        && let Some(bytes) = cells.iter().copied().collect::<Option<Vec<_>>>()
    {
        from.bytes = Cells::Dense(bytes);
    }
    match &from.bytes {"""
    if compact(re.sub(r"//.*", "", runtime)).count(compact(fragment)) != 1:
        raise ValueError("review the tracked source promotion")

    # A successful Option collection requires an initialized cell at each
    # index and preserves iteration order. Use the same optional encoding
    # as copy_checks, which models the subsequent disjoint transfer.
    check = """(set-logic QF_LIA)
(declare-const n Int)
(declare-const size Int)
(declare-const start Int)
(declare-const i Int)
(declare-const cell Int)
(declare-const complete Bool)
(assert (and (<= 9 n 256) (<= 0 start) (<= (+ start n) size)
             (<= 0 i) (< i size) (<= 0 cell 256)))
(assert (=> complete (> cell 0)))
(define-fun promote () Bool (and (= n size) complete))
(define-fun raw () Int (ite (= cell 0) 0 (- cell 1)))
(assert (and promote (or (distinct start 0) (>= i n)
                         (distinct (+ raw 1) cell))))
"""
    return [check, check.replace("(= n size)", "(<= n size)"),
            check.replace("(= n size) complete", "(= n size) true"),
            check.replace("(- cell 1)", "cell")]


def same_slot(runtime):
    """The destination was located in a live allocation of at most 16 MiB.
    Prove the reused ID and source range on both 32- and 64-bit hosts.
    """
    for fragment in [
        """let (d, dst) = self.locate(dest, n)?;
        if readonly_id((src >> 32) as u32) {
            let bytes = Self::global_slice(&self.globals, src, n)?;
            self.storage[d].bytes.write(dst, bytes);
            return Ok(());
        }""",
        """let (s, source) = if dest >> 32 == src >> 32 {
            let offset = src as u32 as usize;
            let end = offset.checked_add(n).ok_or("out of bounds")?;
            if end > self.storage[d].bytes.len() { return Err("out of bounds"); }
            (d, offset..end)
        } else {
            self.locate(src, n)?
        };
        if d == s {""",
    ]:
        if compact(runtime).count(compact(fragment)) != 1:
            raise ValueError(f"review source range reuse: {fragment}")
    test = """(set-logic QF_BV)
(declare-const dst (_ BitVec 64))
(declare-const src (_ BitVec 64))
(declare-const n (_ BitVec 64))
(declare-const size (_ BitVec 64))
(assert (and (bvugt n (_ bv0 64)) (bvule n size) (bvule size (_ bv16777216 64))))
(assert (bvule (bvadd (bvand dst #x00000000ffffffff) n) size))
(assert (= (bvlshr dst (_ bv32 64)) (bvlshr src (_ bv32 64))))
(define-fun offset () (_ BitVec 32) ((_ extract 31 0) src))
(define-fun end32 () (_ BitVec 32) (bvadd offset ((_ extract 31 0) n)))
(define-fun end64 () (_ BitVec 64) (bvadd ((_ zero_extend 32) offset) n))
(define-fun valid32 () Bool (and (bvuge end32 offset) (bvule end32 ((_ extract 31 0) size))))
(define-fun valid64 () Bool (bvule end64 size))
(define-fun fits () Bool (bvule (bvand src #x00000000ffffffff) (bvsub size n)))
(assert (or (distinct ((_ extract 63 32) src) ((_ extract 63 32) dst))
            (distinct valid32 fits) (distinct valid64 fits)
            (and valid32 (distinct ((_ zero_extend 32) end32) end64))))
"""
    return [test, test.replace("bv32 64", "bv33 64"),
            test.replace("(bvuge end32 offset)", "true"),
            test.replace("(bvule end64 size)", "(bvult end64 size)")]


def snapshot(runtime):
    """Check a dense move after successful resolution of both 16-byte ranges."""
    body = """if !is_move && dst.start != source.start && dst.start.abs_diff(source.start) < n {
        return Err("overlapping memcpy");
    }
    match &mut self.storage[d].bytes {
        Cells::Dense(b) if n == 16 => {
            let word = *b[source].first_chunk::<16>().ok_or("out of bounds")?;
            b[dst].copy_from_slice(&word);
        }
        Cells::Dense(b) => b.copy_within(source, dst.start),
        Cells::Tracked(b) => b.copy_within(source, dst.start),
    }"""
    if compact(re.sub(r"//.*", "", runtime)).count(compact(body)) != 1:
        raise ValueError("review the dense 16-byte snapshot")

    def check(order, live=False):
        terms = ["""(set-logic QF_AUFLIA)
(declare-const original (Array Int Int))
(declare-const d Int)
(declare-const s Int)
(declare-const n Int)
(declare-const i Int)
(assert (and (<= 0 d) (<= (+ d 16) n) (<= 0 s) (<= (+ s 16) n)
             (<= 0 i) (< i n)))"""]
        state = "original"
        for index in order:
            read = state if live else "original"
            next_state = f"after{index}"
            terms.append(f"""(define-fun {next_state} () (Array Int Int)
  (store {state} (+ d {index}) (select {read} (+ s {index}))))""")
            state = next_state
        terms.append(f"""(assert (distinct (select {state} i)
  (ite (and (<= d i) (< i (+ d 16))) (select original (+ s (- i d))) (select original i))))""")
        return "\n".join(terms)

    return [check(range(16)), check(range(16), True),
            check(reversed(range(16)), True), check(range(15))]


if __name__ == "__main__":
    sources = [Path(f"src/{name}.rs").read_text() for name in ("runtime", "leaf", "buffer")]
    tests = queries(*extract(*sources))
    tests += copy_checks(sources[0]) + same_slot(sources[0])
    tests += snapshot(sources[0]) + promotion(sources[0])
    script = "".join(q + "\n(check-sat)\n(reset)\n" for q in tests)
    results = subprocess.check_output([sys.argv[1], "-in"], input=script, text=True, timeout=120)
    expected = ["unsat"] * 3 + ["sat"] * 8 + ["unsat", "sat", "sat", "sat"]
    if results.split() != expected + ["unsat", "sat", "sat", "sat"] * 3:
        raise ValueError(f"review buffer import obligations: {results}")
    print("Buffer admission, allocation, initialization and copying verified with twenty negative controls")
