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
        self.allocate(input.len() as u64, false, |_| {
            input.iter().copied().map(Some).collect()
        })
    """, "stack import")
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


if __name__ == "__main__":
    sources = [Path(f"src/{name}.rs").read_text() for name in ("runtime", "leaf", "buffer")]
    tests = queries(*extract(*sources))
    script = "".join(q + "\n(check-sat)\n(reset)\n" for q in tests)
    results = subprocess.check_output([sys.argv[1], "-in"], input=script, text=True, timeout=120)
    if results.split() != ["unsat"] * 3 + ["sat"] * 8:
        raise ValueError(f"review buffer import obligations: {results}")
    print("Buffer admission, allocation and initialization verified with eight negative controls")
