"""Check null, release and replacement cases of guest heap resizing."""
from pathlib import Path
import re
import subprocess
import sys
from buffer_import import compact, extract


def checked_runtime():
    runtime = Path("src/runtime.rs").read_text()
    _, memory, count, base = extract(runtime, Path("src/leaf.rs").read_text(),
                                     Path("src/buffer.rs").read_text())

    def check(name, body):
        actual, = re.findall(r"^    (?:pub\(crate\) )?fn " + name + r"\([^\n]+? \{\n(.*?)^    \}",
                             re.sub(r"//.*", "", runtime), re.M | re.S)
        if compact(actual) != compact(body):
            raise ValueError(f"review heap transition: {name}")

    check("heap_alloc", "self.allocate(size, true, |n| Cells::Tracked(vec![zero.then_some(0); n]))")
    check("heap_index", """
        if ptr as u32 != 0 || ptr >> 63 != 0 {return Err("interior heap pointer");}
        self.heap.get(&((ptr >> 32) as u32)).copied().ok_or("invalid heap pointer")
    """)
    check("heap_free", """
        if ptr == 0 {return Ok(());}
        let index = self.heap_index(ptr)?;
        self.heap.remove(&self.storage[index].id);
        self.release(index);
        Ok(())
    """)
    check("release", """
        let old = self.storage.swap_remove(index);
        self.live -= old.bytes.len();
        if let Some(moved) = self.storage.get(index) {
            if let Ok(i) = self.stack.binary_search_by_key(&moved.id, |item| item.0) {
                self.stack[i].1 = index;
            } else {
                self.heap.insert(moved.id, index);
            }
        }
    """)
    check("heap_resize", """
        if ptr == 0 {return self.heap_alloc(size, false);}
        if size == 0 {self.heap_free(ptr)?; return Ok(0);}
        let index = self.heap_index(ptr)?;
        let n = usize::try_from(size).map_err(|_| "allocation size")?;
        let old = self.storage[index].bytes.len();
        let others = self.live - old;
        if n > MEMORY_LIMIT - others {return Err("memory limit");}
        let id = self.new_id()?;
        self.charge(size)?;
        let a = &mut self.storage[index];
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
    """)
    return memory, count, base


def transition(memory, limit, base):
    # The allocation map is projected onto the requested ID. The host
    # usize width determines the failure of try_from(size) before admission.
    return f"""(set-logic QF_LIA)
(declare-const id Int)
(declare-const off Int)
(declare-const mapped Bool)
(declare-const last Int)
(declare-const size Int)
(declare-const old Int)
(declare-const live Int)
(declare-const count Int)
(declare-const fuel Int)
(declare-const host32 Bool)
(assert (and (<= 0 id 4294967295) (<= 0 off 4294967295)
             (<= 0 last 2147483647) (<= 0 size 18446744073709551615)
             (<= 0 old live 16777216) (<= 0 count 65536)
             (<= 0 fuel 18446744073709551615)
             (=> mapped (and (> count 0) (> id 0) (or (<= id last) (>= id 3221225472))))))
(define-fun null () Bool (and (= id 0) (= off 0)))
(define-fun release () Bool (and (not null) (= size 0)))
(define-fun ptr () Int (+ (* id 4294967296) off))
(define-fun others () Int (ite null live (- live old)))
(define-fun remaining () Int (- {memory} others))
(define-fun fits () Bool (or (not host32) (<= size 4294967295)))
(define-fun lookup () Int (ite (or (distinct off 0) (>= id 2147483648)) 1 (ite mapped 0 2)))
(define-fun reserve () Int
  (ite (not fits) 3
  (ite (or (> size remaining) (and null (>= count {limit}))) 4
  (ite (>= last (- {base} 1)) 5 (ite (< fuel size) 6 0)))))
(define-fun status () Int
  (ite null reserve (ite (or (= size 0) (distinct lookup 0)) lookup reserve)))
(define-fun success () Bool (= status 0))
(define-fun issued () Bool (and success (not release)))
(define-fun result () Int (ite issued (* (+ last 1) 4294967296) 0))
(define-fun next-live () Int (ite success (+ others size) live))
(define-fun next-count () Int
  (ite success (ite null (+ count 1) (ite release (- count 1) count)) count))
(define-fun next-fuel () Int (ite issued (- fuel size) fuel))
"""


# Compare the implementation's first-error order with disjoint cases.
# Allocation on a null pointer has priority even for a zero-byte request.
CHECK = """
(define-fun bad () Bool (or (> off 0) (>= ptr 9223372036854775808)))
(define-fun known () Bool (and (not bad) (or (= ptr 0) mapped)))
(define-fun free () Bool (and (> ptr 0) (= size 0)))
(define-fun demand () Int (+ live size (ite (= ptr 0) 0 (- old))))
(define-fun objects () Int (+ count (ite (= ptr 0) 1 (ite free (- 1) 0))))
(define-fun too-wide () Bool (and host32 (>= size 4294967296)))
(define-fun within () Bool (and (<= demand 16777216) (<= objects 65536)))
(define-fun ready () Bool (and known (not too-wide) within))
(define-fun has-id () Bool (< last 2147483647))
(assert (or
  (distinct (= status 1) bad)
  (distinct (= status 2) (and (not bad) (not known)))
  (distinct (= status 3) (and known too-wide))
  (distinct (= status 4) (and known (not too-wide) (not within)))
  (distinct (= status 5) (and ready (not free) (not has-id)))
  (distinct (= status 6) (and ready (not free) has-id (< fuel size)))
  (distinct success (and ready (or free (and has-id (>= fuel size)))))
  (and success (or (distinct next-live demand) (distinct next-count objects)
                   (distinct (+ size next-fuel) fuel)
                   (distinct (= result 0) free)
                   (and (not free) (or (<= result ptr) (>= result 9223372036854775808)))))
  (and (not success) (or (distinct next-live live) (distinct next-count count)
                         (distinct next-fuel fuel)))))
"""


if __name__ == "__main__":
    model = transition(*checked_runtime())
    tests = [model]
    for before, after in [
        ("(ite null reserve", "(ite (and null (> size 0)) reserve"),
        ("(or (= size 0) (distinct lookup 0))", "(distinct lookup 0)"),
        ("(>= id 2147483648)", "(> id 2147483648)"),
        ("(not fits)", "false"),
        ("(and null (>= count", "(and true (>= count"),
        ("(- live old)", "live"),
        ("(>= last", "(> last"),
        ("(< fuel size)", "(<= fuel size)"),
        ("(ite issued (- fuel size) fuel)", "(- fuel size)"),
    ]:
        if model.count(before) != 1:
            raise ValueError(f"review heap control: {before}")
        tests.append(model.replace(before, after))
    script = "".join(q + CHECK + "(check-sat)\n(reset)\n" for q in tests)
    answers = subprocess.check_output([sys.argv[1], "-in"], input=script, text=True, timeout=120)
    if answers.split() != ["unsat"] + ["sat"] * (len(tests)-1):
        raise ValueError(f"review heap transition: {answers}")
    print("Heap resize admission, accounting and nine negative controls verified")
