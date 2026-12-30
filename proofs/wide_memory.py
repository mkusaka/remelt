"""Symbolic checks for a pair of little-endian guest word accesses."""
from pathlib import Path
import re
import subprocess
import sys
import tempfile


PROBE = """define i64 @probe(ptr %src, ptr %dst) {
%v = load i128, ptr %src, align 1
%p = alloca i128, align 16
store i128 %v, ptr %p, align 16
%w = load i128, ptr %p, align 16
store i128 %w, ptr %dst, align 1
%z = load i128, ptr %dst, align 1
%h = lshr i128 %z, 64
%r = trunc i128 %h to i64
ret i64 %r
}
"""


def check(solver, text, expected="unsat"):
    answer = subprocess.check_output([solver, "-in", "-T:10"],
                                     input="(set-logic QF_BV)\n" + text + "\n(check-sat)\n",
                                     timeout=15, text=True)
    if answer.strip() != expected:
        raise ValueError(f"expected {expected}, got {answer}")


def bounds(step):
    # A real allocation has at most 16 MiB. GEP interprets the low 32 bits
    # as signed, whereas locate converts them to an unsigned byte offset.
    # A successful first store can precede a failing second store.
    return f"""
(declare-const ptr (_ BitVec 64))
(declare-const size (_ BitVec 64))
(declare-const init (_ BitVec 16))
(assert (bvule size (_ bv16777216 64)))
(define-fun offset ((p (_ BitVec 64))) (_ BitVec 64) ((_ zero_extend 32) ((_ extract 31 0) p)))
(define-fun delta () (_ BitVec 64)
  (bvadd ((_ sign_extend 32) ((_ extract 31 0) ptr)) (_ bv{step} 64)))
(define-fun valid () Bool (= delta ((_ sign_extend 32) ((_ extract 31 0) delta))))
(define-fun next () (_ BitVec 64)
  (bvor (bvand ptr #xffffffff00000000) (offset delta)))
(define-fun fits ((p (_ BitVec 64)) (n (_ BitVec 64))) Bool
  (bvule (bvadd (offset p) n) size))
(define-fun low () Bool (and valid (fits ptr (_ bv8 64))))
(define-fun both () Bool (and low (fits next (_ bv8 64))))
(define-fun readable () Bool (and both (= ((_ extract 7 0) init) #xff)
                                       (= ((_ extract 15 8) init) #xff)))
(assert (or
  (distinct ((_ extract 63 32) ptr) ((_ extract 63 32) next))
  (and low (distinct (offset next) (bvadd (offset ptr) (_ bv8 64))))
  (distinct both (fits ptr (_ bv16 64)))
  (distinct readable (and (fits ptr (_ bv16 64)) (= init #xffff)))
  (distinct (and low (not both))
            (and (fits ptr (_ bv8 64)) (not (fits ptr (_ bv16 64)))))))
"""


def require(text, fragment):
    def compact(s):
        return "".join(s.split())

    if compact(text).count(compact(fragment)) != 1:
        raise ValueError(f"review wide memory primitive: {fragment}")


def runtime(source):
    require(source, "const MEMORY_LIMIT: usize = 16 * 1024 * 1024;")
    # The locate proof checks slot selection. Here only the offset and
    # extent of a resolved allocation participate in the address check.
    locate, = re.findall(r"fn locate\(&self, ptr: u64, n: usize\).*?\n    }", source, re.S)
    require(locate, "let offset = ptr as u32 as usize;")
    if locate.count("let offset") != 1:
        raise ValueError("review guest offset extraction")
    require(source, """let displacement = signed(index, width);
        let offset = if stride == 1 {""")
    require(source, """let shift = 64 - w.clamp(1, 64);
        ((v << shift) as i64) >> shift""")
    require(locate, """let end = offset.checked_add(n).ok_or("out of bounds")?;
        if end > self.storage[index].bytes.len() { return Err("out of bounds"); }
        Ok((index, offset..end))""")
    require(source, """let (index, range) = self.locate(ptr, n)?;
        Ok(&mut self.storage[index].bytes.tracked()?[range])""")
    require(source, """let sum = i64::from(ptr as i32)
        .checked_add(displacement).ok_or("offset overflow")?;
        i32::try_from(sum)""")
    require(source, "Ok(pack(ptr, offset as u32))")
    require(source, "(ptr & 0xffff_ffff_0000_0000u64) | (offset as u64)")
    # Match every arm in order, including the checked partial-width path.
    # The symbolic two-word execution below uses the full-width arm.
    require(source, """let (index, range) = self.locate(ptr, width.div_ceil(8) as usize)?;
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
        };
        let get = |b: &Option<u8>| b.ok_or("uninitialized byte");
        match bytes {
            [a] if width == 8 => return Ok(get(a)? as u64),
            [a,b] if width == 16 => return Ok(u16::from_le_bytes([get(a)?,get(b)?]) as u64),
            [a,b,c,d] if width == 32 => {
                return Ok(u32::from_le_bytes([get(a)?,get(b)?,get(c)?,get(d)?]) as u64);
            }
            [a,b,c,d,e,f,g,h] if width == 64 => {
                return Ok(u64::from_le_bytes([get(a)?,get(b)?,get(c)?,get(d)?,
                    get(e)?,get(f)?,get(g)?,get(h)?,]));
            }
            _ => {
                for (out, byte) in buf.iter_mut().zip(bytes) { *out = get(byte)?; }
            }
        }
        Ok(u64::from_le_bytes(buf) & mask(width))""")
    require(source, """let (index, range) = self.locate(ptr, width.div_ceil(8) as usize)?;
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
        };
        match (width,bytes) {
            (8,[a]) => *a = Some(value as u8),
            (16,b) => b.copy_from_slice(&(value as u16).to_le_bytes().map(Some)),
            (32,b) => b.copy_from_slice(&(value as u32).to_le_bytes().map(Some)),
            (64,b) => b.copy_from_slice(&value.to_le_bytes().map(Some)),
            (_,b) => {
                for (out,byte) in b.iter_mut().zip((value & mask(width)).to_le_bytes()) {
                    *out = Some(byte)
                }
            }
        }
        Ok(())""")
    require(source, "u64::MAX.checked_shr(64u32.saturating_sub(w)).unwrap_or(0)")


def byte(value, i):
    return f"((_ extract {8*i+7} {8*i}) {value})"


def little_endian(data):
    value = data[0]
    for b in data[1:]:
        value = f"(concat {b} {value})"
    return value


def execute(source, step):
    # The addresses are relative to the original pointers. Only the initial
    # source read precedes the stores, so source and destination may overlap.
    require(source, """"probe" => {
        if args.len() != 2 { return Err("argument count"); }
        let mut entry = Frame::new(0, 19, m.mark());
        entry.regs[0] = args[0] & mask(64);
        entry.regs[1] = args[1] & mask(64);
        entry
    },""")
    body, = re.findall(r"\(0,0,0\) => \{\nm\.charge\(19\)\?;\n(.*?)\nm\.restore\(fr.mark\);", source, re.S)
    lines = iter(body.splitlines())

    def take(pattern):
        line = next(lines)
        match = re.fullmatch(pattern, line)
        if not match:
            raise ValueError(f"review wide memory instruction: {line}")
        return match.groups()

    addresses = {0: ("src", 0), 1: ("dst", 0)}
    words = {}
    definitions = ["(declare-const input (_ BitVec 128))"]

    def fresh(index):
        reg = int(index)
        if reg >= 19 or reg in words or reg in addresses:
            raise ValueError(f"unexpected assignment to r[{reg}]")
        return reg

    memory = {("src", i): byte("input", i) for i in range(16)}
    for op, area in [("load", "src"), ("store", "temp"), ("load", "temp"),
                     ("store", "dst"), ("load", "dst")]:
        if area == "temp" and op == "store":
            reg, = take(r"r\[(\d+)\] = m.alloc\(16\)\?;")
            addresses[fresh(reg)] = (area, 0)
        reg, base, displacement = take(r"r\[(\d+)\] = gep\(r\[(\d+)\], 1, 64, (\d+)u64\)\?;")
        if addresses[int(base)] != (area, 0) or int(displacement) != step:
            raise ValueError("unexpected high pointer")
        addresses[fresh(reg)] = (area, step)
        for offset in (0, step):
            if op == "load":
                dest, ptr = take(r"r\[(\d+)\] = m.load\(r\[(\d+)\], 64\)\?;")
                word = little_endian([memory[area, offset+i] for i in range(8)])
                words[fresh(dest)] = f"w{dest}"
                definitions.append(f"(define-fun w{dest} () (_ BitVec 64) {word})")
            else:
                ptr, src = take(r"m.store\(r\[(\d+)\], 64, r\[(\d+)\]\)\?;")
                for i in range(8):
                    memory[area, offset+i] = byte(words[int(src)], i)
            if addresses[int(ptr)] != (area, offset):
                raise ValueError("wrong load/store address")
    dest, reg = take(r"r\[(\d+)\] = if 1u64 != 0 \{ r\[(\d+)\] } else \{ r\[\2\] };")
    take(r"let result = r\[" + dest + r"\] & mask\(64\);")
    if list(lines):
        raise ValueError("extra memory operations")
    fresh(dest)
    temp = little_endian([memory["temp", i] for i in range(16)])
    output = little_endian([memory["dst", i] for i in range(16)])
    return "\n".join(definitions) + f"""
(assert (or (distinct {temp} input) (distinct {output} input)
            (distinct {words[int(reg)]} ((_ extract 127 64) input))))"""


def verify(compiler, solver):
    wide = Path("src/wide.rs").read_text()
    step, = re.findall(r"Inst::Gep\(next, base, 1, 64, Val::Imm\((\d+)\)\)", wide)
    if not 0 <= int(step) <= 0x7fff_ffff:
        raise ValueError("unexpected displacement")
    check(solver, bounds(int(step)))
    check(solver, bounds(7), "sat")
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "copy.ll"
        path.write_text(PROBE)
        subprocess.run(["llvm-as", path, "-o", path.with_suffix(".bc")], check=True)
        for flags in ([], ["--opt"]):
            source = subprocess.check_output([compiler, "emit", path, *flags], text=True)
            runtime(source)
            check(solver, execute(source, int(step)))
            for before, after in [
                ("m.store(r[15], 64, r[14])", "m.store(r[15], 64, r[13])"),
                ("{ r[18] } else { r[18] }", "{ r[17] } else { r[17] }"),
            ]:
                require(source, before)
                check(solver, execute(source.replace(before, after), int(step)), "sat")
            print(flags, "wide word accesses, copy, high result and negative controls passed")


if __name__ == "__main__":
    verify(*sys.argv[1:])
