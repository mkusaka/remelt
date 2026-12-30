"""Check the resolved mutable byte windows of Machine::load and Machine::store."""
from pathlib import Path
import re
import subprocess
import sys


def extract(source):
    # The model starts at a resolved mutable window. Match the load prefix
    # too, so an early return cannot bypass the modeled reads.
    def body(signature, indent="    "):
        start, = re.findall(r"^" + indent + r"pub\(crate\) fn " + signature
                            + r" (\{.*?^" + indent + r"\})", source, re.M | re.S)
        return "".join(re.sub(r"^ *//.*$", "", start, flags=re.M).split())

    load = body(r"load\(&mut self, ptr: u64, width: u32\) -> Trap<u64>")
    store = body(r"store\(&mut self, ptr: u64, width: u32, value: u64\) -> Trap<\(\)>")
    read = "".join("""let (index, range) = self.locate(ptr, width.div_ceil(8) as usize)?;
        let bytes = match &self.storage[index].bytes {
            Cells::Dense(b) => {
                let word = match b[range] {
                    [a] => u64::from(a),
                    [a, b] => u64::from(u16::from_le_bytes([a, b])),
                    [a, b, c, d] => u64::from(u32::from_le_bytes([a, b, c, d])),
                    [a, b, c, d, e, f, g, h] => u64::from_le_bytes([a, b, c, d, e, f, g, h]),
                    ref bytes => {
                        let n = bytes.len().min(8);
                        buf[..n].copy_from_slice(&bytes[..n]);
                        u64::from_le_bytes(buf)
                    }
                };
                return Ok(word & mask(width));
            }
            Cells::Tracked(b) => &b[range],
        };""".split())
    write = "".join("""let (index, range) = self.locate(ptr, width.div_ceil(8) as usize)?;
        let bytes = match &mut self.storage[index].bytes {
            Cells::Dense(b) => {
                let bytes = &mut b[range];
                match width {
                    8 => bytes[0] = value as u8,
                    16 => bytes.copy_from_slice(&(value as u16).to_le_bytes()),
                    32 => bytes.copy_from_slice(&(value as u32).to_le_bytes()),
                    64 => bytes.copy_from_slice(&value.to_le_bytes()),
                    _ => {
                        let n = bytes.len().min(8);
                        bytes[..n].copy_from_slice(&(value & mask(width)).to_le_bytes()[..n]);
                    }
                }
                return Ok(());
            }
            Cells::Tracked(b) => &mut b[range],
        };""".split())
    prefix = "".join("""{
        let mut buf = [0; 8];
        if readonly_id((ptr >> 32) as u32) {
            let n = width.div_ceil(8) as usize;
            let source = Self::global_slice(&self.globals, ptr, n)?;
            buf.get_mut(..n)
                .ok_or("invalid load width")?
                .copy_from_slice(source);
            return Ok(u64::from_le_bytes(buf) & mask(width));
        }""".split())
    before, arms = load.split(read + 'letget=|b:&Option<u8>|b.ok_or("uninitializedbyte");match(width,bytes){')
    writes = "{" + write + "match(width,bytes){"
    orders = {}
    for width in (8, 16, 32, 64):
        names = "abcdefgh"[:width // 8]
        head = f"({width},[{','.join(names)}])=>"
        if width == 8:
            read = "returnOk(get(a)?asu64),"
            orders[width] = [0]
            writes += "(8,[a])=>*a=Some(valueasu8),"
        else:
            start = f"u{width}::from_le_bytes(["
            args = arms.split(start, 1)[1].split("])", 1)[0]
            order = [names.index(c) for c in re.findall(r"get\(([a-h])\)\?", args)]
            if len(order) != len(names) or args.rstrip(",") != ",".join(f"get({names[i]})?" for i in order):
                raise ValueError(f"review {width}-bit load accessors")
            orders[width] = order
            cast = "asu64" if width < 64 else ""
            expr = f"returnOk({start}{args}]){cast})"
            read = expr + "," if width == 16 else "{" + expr + ";}"
            word = "value" if width == 64 else f"(valueasu{width})"
            writes += f"({width},b)=>b.copy_from_slice(&{word}.to_le_bytes().map(Some)),"
        if not arms.startswith(head + read):
            raise ValueError(f"review {width}-bit load arm")
        arms = arms[len(head + read):]
    writes += ("(_,b)=>{for(out,byte)inb.iter_mut().zip((value&mask(width)).to_le_bytes())"
               "{*out=Some(byte)}}}Ok(())}")
    if store != writes or arms != ("_=>{for(out,byte)inbuf.iter_mut().zip(bytes){*out=get(byte)?;}}}"
                                  "Ok(u64::from_le_bytes(buf)&mask(width))}"):
        raise ValueError("review window store or load fallback")
    mask = body(r"mask\(w: u32\) -> u64", indent="")
    if before != prefix or mask != "{u64::MAX.checked_shr(64u32.saturating_sub(w)).unwrap_or(0)}":
        raise ValueError("review load prefix and mask body")
    return orders


def word(x):
    return f"(_ bv{x} 64)"


def lane(x, i):
    return f"((_ extract {8*i+7} {8*i}) {x})"


def packed(lanes):
    result = lanes[0]
    for high in lanes[1:]:
        result = f"(concat {high} {result})"
    return result


def mismatch(width, orders, reverse=False, unmasked=False, skip_last=False, dense=False):
    n = (width + 7) // 8
    mask = word((1 << width) - 1)
    actual_mask = f"(bvlshr #xffffffffffffffff (bvsub (_ bv64 64) {word(width)}))"
    # The dense source arms above bind consecutive bytes by slice length.
    order = range(n) if dense else orders.get(width, range(n))
    ready = "(and " + " ".join(f"(= ((_ extract {i} {i}) init) #b1)" for i in order) + ")"
    data = packed([lane("old", i) for i in order] + ["#x00"] * (8-n))
    # The generic path masks after a zero-padded load and before a store.
    value = "value"
    if dense or width not in orders:
        data = f"(bvand {data} {actual_mask})"
    if width not in orders and not unmasked:
        value = f"(bvand value {actual_mask})"
    written = [lane(value, i) for i in range(n)]
    if reverse:
        written.reverse()
    result = packed(written + [lane("old", i) for i in range(n, 8)])
    count = n - int(skip_last)
    flags = packed(["#b1"] * count + [f"((_ extract {i} {i}) init)" for i in range(count, 8)])
    keep = word((1 << 64) - (1 << (8*n)))
    return f"""(or (distinct {ready} (= ((_ extract {n-1} 0) init) (_ bv{(1<<n)-1} {n})))
             (and {ready} (distinct {data} (bvand old {mask})))
             (distinct {flags} (bvor init (_ bv{(1<<n)-1} 8)))
             (distinct {result} (bvor (bvand old {keep}) (bvand value {mask}))))"""


def verify(source, solver):
    orders = extract(source)
    # Retaining a known expression as a subexpression must not suffice.
    for old, new in [
        ("let mut buf = [0; 8];", "let mut buf = [0; 8]; if width == 13 { return Ok(0); }"),
        ("u64::MAX.checked_shr(64u32.saturating_sub(w)).unwrap_or(0)",
         "u64::MAX.checked_shr(64u32.saturating_sub(w)).unwrap_or(0) ^ 1"),
    ]:
        try:
            extract(source.replace(old, new, 1))
        except ValueError:
            continue
        raise ValueError("unexpected acceptance of a changed load prefix or mask")
    # Reversed and repeated operands exercise value and initialization checks.
    swapped = extract(source.replace("get(a)?, get(b)?", "get(b)?, get(a)?", 1))
    repeated = extract(source.replace("get(a)?, get(b)?", "get(a)?, get(a)?", 1))
    tests = [mismatch(w, orders) for w in range(1, 65)]
    tests += ["(and (= init #xff) " + mismatch(w, orders, dense=True) + ")" for w in range(1, 65)]
    tests += [mismatch(16, swapped), "(and (= old (_ bv0 64)) " + mismatch(16, repeated) + ")",
              mismatch(64, orders, reverse=True), mismatch(13, orders, unmasked=True),
              mismatch(32, orders, skip_last=True)]
    script = """(set-logic QF_BV)
(declare-const old (_ BitVec 64))
(declare-const value (_ BitVec 64))
(declare-const init (_ BitVec 8))
"""
    script += "".join(f"(push)\n(assert {q})\n(check-sat)\n(pop)\n" for q in tests)
    answers = subprocess.check_output([solver, "-in"], input=script, text=True, timeout=120)
    if answers.split() != ["unsat"] * 128 + ["sat"] * 5:
        raise ValueError("review byte windows and negative controls")
    print("64 widths for dense and tracked byte windows, five solver and two source controls verified")


if __name__ == "__main__":
    verify(Path("src/runtime.rs").read_text(), sys.argv[1])
