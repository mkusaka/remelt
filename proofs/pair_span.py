"""Cross-check emitted C and Rust pair specializations against their machine blocks."""
from pathlib import Path
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def require(value, message):
    if not value:
        raise ValueError(message)


def emit(compiler):
    fixture = (ROOT / "tests/record_abi.rs").read_text().split(
        "fn pair_fast_path_preserves_fuel_traps_padding_and_span_checks()", 1)[1]
    ir = fixture.split('let ir = r#"', 1)[1].split('"#;', 1)[0]
    with tempfile.TemporaryDirectory() as tmp:
        directory = Path(tmp)
        (directory / "pairs.ll").write_text(ir)
        subprocess.run([str(Path(compiler).resolve()), "emit", "pairs.ll",
                        "--emit", "c-abi", "-o", "package"], cwd=directory, check=True)
        subprocess.run([str(Path(compiler).resolve()), "emit", "pairs.ll",
                        "-o", "ordinary.rs"], cwd=directory, check=True)
        return (directory / "package/lib.rs").read_text(), (directory / "ordinary.rs").read_text()


def bv(n):
    return f"(_ bv{n} 64)"


def writes(stores):
    # The byte relation is little endian. Start with unconstrained host data.
    parts = [f"((_ extract {i*8+7} {i*8}) old)" for i in range(16)]
    for start, end, register, length in stores:
        require(0 <= start < end <= 16 and end - start == length <= 8,
                "unexpected record slice")
        for i in range(length):
            parts[start+i] = f"((_ extract {i*8+7} {i*8}) r{register})"
    value = parts[0]
    for part in parts[1:]:
        value = f"(concat {part} {value})"
    return value


def outcome(costs, transfer, arithmetic, stores):
    # Charge sequentially, preserving the position of any arithmetic failure.
    fuel = "fuel"
    missing = []
    for cost in costs:
        missing.append(f"(bvult {fuel} {bv(cost)})")
        fuel = f"(bvsub {fuel} {bv(cost)})"
    status = (f"(ite (or {' '.join(missing)}) #b01 "
              f"(ite {arithmetic} #b10 (ite (bvult {fuel} {bv(transfer)}) #b01 #b00)))")
    return f"(let ((s {status})) (concat s (ite (= s #b00) {writes(stores)} old)))"


def formulas(source, index):
    name = ("split", "mixed")[index]
    first = (64, 32)[index]
    arg = "a2.to_bits()" if index else "a2"
    arguments = f"[s0.token,a1 as u64,{arg} as u64,]"
    start = source.index(f"fn remelt_pair_{index}(")
    fast = source[start:].split("\n}", 1)[0]
    bridge = source.split(f'fn remelt_bridge_{index}_span(', 1)[1].split("\n}", 1)[0]
    require(f"return Some(remelt_pair_{index}(bytes,{arguments},fuel));" in bridge and
            f'remelt_run_spans::<false>("{name}",bytes,&{arguments},&[s0,],fuel)' in bridge,
            "bridge argument forwarding changed")
    require('Err("out of fuel") => (1,0)' in bridge and 'Err(_) => (2,0)' in bridge,
            "status encoding changed")
    wire = re.search(r"if REMELT_PAIR_FITS_\d && s0.token == \(1u64 << (\d+)\) && "
                     r"s0.extent == (\d+) && bytes.len\(\) == (\d+) \{", bridge)
    require(wire, "unrecognized wire guard")
    shift, extent, size = map(int, wire.groups())
    guard = (f"(and (= token {bv(1 << shift)}) (= extent {bv(extent)}) "
             f"(= size {bv(size)}))")
    fits = f"const REMELT_PAIR_FITS_{index}: bool = 2 < ALLOCATION_LIMIT && 25 <= MEMORY_LIMIT;"
    require(fits in source and "const MEMORY_LIMIT: usize = 16 * 1024 * 1024;" in source and
            "const ALLOCATION_LIMIT: usize = 65536;" in source, "allocation bounds changed")
    generic = source.split(f"({index},0,0) => {{\n", 1)[1].split("m.restore(fr.mark);", 1)[0]
    block = int(re.match(r"m.charge\((\d+)\)\?;", generic)[1])
    # The two fixture globals cost 5 and 4 respectively.
    install = source.split("fn install(m: &mut Machine) -> Trap<()> {", 1)[1].split("Ok(())}", 1)[0]
    require(install.strip() == r'''m.install_global(b"\x00\x00\x00\x00\x00")?;
m.install_writable(0,b"\x07\x00\x00\x00")?;''', "fixture globals changed")
    entry = source.split(f'"{name}" => {{', 1)[1].split("entry\n},", 1)[0]
    args = [f"r[{i}] = args[{i}] & mask({width});" for i, width in enumerate((64, first, 64))]
    for i, line in enumerate(args):
        require(line.replace("r[", "entry.regs[") in entry, "machine argument mask changed")
    scalar = [] if index else ['r[3] = bin("sdiv", 64, r[1], r[2])?;',
                               'r[4] = bin("srem", 64, r[1], r[2])?;']
    # Shared scalar operations receive the same masked inputs. Abstract their
    # outputs and possible trap independently instead of assuming division laws.
    address = (7, 5)[index]
    shape = [f"m.charge({block})?;", *scalar,
             f"r[{address}] = gep(r[0], 1, 64, 8u64)?;",
             f"m.store(r[0], {first}, r[{3 if not index else 1}])?;",
             f"m.store(r[{address}], 64, r[{4 if not index else 2}])?;",
             "let result = 0u64 & mask(0);"]
    require(generic.strip().splitlines() == shape, "machine effect sequence changed")
    stores = [(0, first//8, 3 if not index else 1, first//8), (8, 16, 4 if not index else 2, 8)]
    lines = [s.strip() for s in fast.splitlines()[1:] if s.strip() and not s.strip().startswith("//")]
    pre = int(re.fullmatch(r'let left = fuel.checked_sub\((\d+)\).ok_or\("out of fuel"\)\?;', lines[0])[1])
    post = int(re.fullmatch(r'left.checked_sub\((\d+)\).ok_or\("out of fuel"\)\?;', lines[-4])[1])
    require(lines[1:-4] == [f"let mut r = [0u64;{address+1}];", *args, *scalar,
                             f"r[{address}] = args[0] + 8;"] and lines[-1] == "Ok(0)",
            "specialized register or effect order changed")
    copies = []
    for line in lines[-3:-1]:
        match = re.fullmatch(r"bytes\[(\d*)\.\.(\d+)\].copy_from_slice\(&r\[(\d+)\]"
                             r"\.to_le_bytes\(\)\[\.\.(\d+)\]\);", line)
        require(match, "unrecognized little-endian store")
        copies.append(tuple(int(x or 0) for x in match.groups()))
    failure = "false" if index else "trapped"
    expected = outcome([16, 5, 4, block], 16, failure, stores)
    actual = outcome([pre], post, failure, copies)
    return f"(or (distinct {guard} valid) (distinct {expected} {actual}))"


def rust_guard(source, ordinary, index):
    name = ("split", "mixed")[index]
    signature = f"fn remelt_pair_{index}("
    def implementation(code):
        return code.split(signature, 1)[1].split(f"const REMELT_PAIR_FITS_{index}", 1)[0]
    require(implementation(source) == implementation(ordinary),
            "Rust and C scalar record functions differ")
    require(f"const REMELT_PAIR_FITS_{index}: bool = 2 < ALLOCATION_LIMIT && 25 <= MEMORY_LIMIT;"
            in ordinary, "Rust allocation guard changed")
    buffer = ordinary.split("pub fn run_with_buffer_at<const POS: usize>", 1)[1].split(
        "with_buffer(bytes,args,fuel,", 1)[0]
    match = re.search(
        rf'if POS == (\d+) && name == "{name}" && REMELT_PAIR_FITS_{index} && '
        r'bytes.len\(\) == (\d+) && args.len\(\) == (\d+) \{\s+'
        rf'return remelt_pair_{index}\(bytes,\[1u64 << (\d+),args\[0\],args\[1\]\],fuel\)'
        r'\.map_err\(String::from\)\s+\}', buffer)
    require(match, "unrecognized Rust argument forwarding")
    position, size, arity, shift = map(int, match.groups())
    valid = f"(and (= pos {bv(0)}) (= size {bv(16)}) (= arity {bv(2)}))"
    actual = f"(and (= pos {bv(position)}) (= size {bv(size)}) (= arity {bv(arity)}))"
    return f"(or (distinct {valid} {actual}) (and {actual} (distinct {bv(1<<shift)} {bv(1<<32)})))"


def check(source, ordinary, solver):
    require("fn remelt_pair_2(" not in source, "guest load should require machine fallback")
    body = source.split("fn remelt_run_spans<const POINTER: bool>", 1)[1].split("\n}", 1)[0]
    charges = body.split("m.charge(bytes.len() as u64)?;")
    require(len(charges) == 3 and "remelt_span_layout(descriptors, bytes.len())?" in charges[0]
            and "let value = execute(name, args, &mut m)?;" in charges[1]
            and "bytes.copy_from_slice(&result);" in charges[2],
            "machine span charge or commit sequence changed")
    queries = []
    for index in (0, 1):
        queries.append(formulas(source, index))
        queries.append(rust_guard(source, ordinary, index))
    for before, after in [("POS == 0", "POS == 1"), ("args.len() == 2", "args.len() == 1"),
                          ("[1u64 << 32,args[0]", "[1u64 << 31,args[0]")]:
        queries.append(rust_guard(source, ordinary.replace(before, after), 0))
    for before, after, index in [
        ("fuel.checked_sub(33)", "fuel.checked_sub(32)", 0),
        ("left.checked_sub(16)", "left.checked_sub(17)", 0),
        ("bytes[8..16].copy_from_slice(&r[4]", "bytes[8..16].copy_from_slice(&r[3]", 0),
        ("bytes[..4].copy_from_slice(&r[1].to_le_bytes()[..4]",
         "bytes[..8].copy_from_slice(&r[1].to_le_bytes()[..8]", 1),
        ("s0.extent == 16", "s0.extent == 17", 1),
    ]:
        queries.append(formulas(source.replace(before, after), index))
    prelude = """(set-logic QF_BV)
(declare-const old (_ BitVec 128))
(declare-const trapped Bool)
(define-sort Word () (_ BitVec 64))
"""
    for word in ["pos", "arity", "fuel", "token", "size", "extent", "r1", "r2", "r3", "r4"]:
        prelude += f"(declare-const {word} Word)\n"
    prelude += """(define-fun valid () Bool
(and (= ((_ extract 63 32) token) #x00000001) (= ((_ extract 31 0) token) #x00000000)
     (= ((_ extract 63 63) extent) #b0) (= extent size) (= size (_ bv16 64))))
"""
    script = prelude + "".join(f"(push)\n(assert {q})\n(check-sat)\n(pop)\n" for q in queries)
    got = subprocess.check_output([solver, "-in"], input=script, text=True, timeout=30)
    require(got.splitlines() == ["unsat"] * 4 + ["sat"] * 8, f"unexpected solver results {got}")
    print("Two emitted pairs matched across Rust and C guards, with eight mutations detected.")


if __name__ == "__main__":
    check(*emit(sys.argv[1]), sys.argv[2])
