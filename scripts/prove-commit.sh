#!/usr/bin/env bash
# Extract the checked charge and the exact post-access validation and commit tail.
set -euo pipefail
cd "$(dirname "$0")/.."
verifier=$(command -v "${KANI:-kani}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 - "$work/proof.rs" <<'PY'
from pathlib import Path
import sys

runtime = Path("src/runtime.rs").read_text()
buffer = Path("src/buffer.rs").read_text()
charge = "    pub(crate) fn charge(&mut self, n: u64) -> Trap<()> {"
access = "    let output = machine.access(ptr, bytes.len())?;\n"
if runtime.count(charge) != 1 or buffer.count(access) != 1:
    raise SystemExit("Review the charge and output extraction boundaries")
start = runtime.index(charge)
end = runtime.index("\n    }",start) + len("\n    }")
dense = "    if let Some(output) = machine.dense_buffer(ptr, bytes.len())? {\n"
if buffer.count(dense) != 1:
    raise SystemExit("Review the dense commit path")
body = buffer[buffer.index(dense):buffer.index(access)]
body = body.replace("machine.dense_buffer(ptr, bytes.len())?", "dense")
tail = buffer.split(access)[1]
if not tail.startswith("    if output.iter().any(Option::is_none)") or not tail.endswith("    Ok(result)\n}\n"):
    raise SystemExit("Review the buffer commit tail")
Path(sys.argv[1]).write_text("""#![forbid(unsafe_code)]
type Trap<T> = Result<T,&'static str>;
struct Machine {fuel:u64}
impl Machine {
""" + runtime[start:end] + """
}
fn finish(bytes:&mut [u8], output:&mut [Option<u8>], dense:Option<&[u8]>, result:u64) -> Trap<u64> {
""" + body + tail)
PY
cd "$work"
cat >> proof.rs <<'RS'

#[kani::proof]
#[kani::unwind(5)]
fn checked_commit_tail() {
    let original: [u8;4] = kani::any();
    let mut host = original;
    let mut output: [Option<u8>;4] = kani::any();
    let dense: Option<[u8; 4]> = kani::any();
    let saved = dense.map(|b| b.map(Some)).unwrap_or(output);
    let fuel: u64 = kani::any();
    let result: u64 = kani::any();
    let mut machine = Machine {fuel};
    let actual = machine.charge(4).and_then(|_| finish(&mut host, &mut output, dense.as_ref().map(|b| b.as_slice()), result));
    let ready = saved[0].is_some() && saved[1].is_some()
             && saved[2].is_some() && saved[3].is_some();
    if fuel >= 4 && ready {
        assert_eq!(actual.ok(), Some(result));
        for i in 0..4 {
            assert_eq!(Some(host[i]), saved[i]);
        }
    } else {
        assert!(actual.is_err());
        assert_eq!(host, original);
    }
    assert_eq!(machine.fuel, if fuel >= 4 {fuel-4} else {fuel});
}
RS
RUSTFLAGS=--edition=2024 "$verifier" --output-format terse proof.rs
