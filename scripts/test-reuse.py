"""Exercise source reuse with a disposable offline downstream build on Linux."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
HELPER = ROOT / "scripts/reuse-generated.sh"


def run(*args, success=True):
    result = subprocess.run(args, capture_output=True)
    if (result.returncode == 0) != success:
        raise SystemExit(result.stderr.decode(errors="replace") or "Unexpected command status")
    return result.stdout


def build(label, fresh):
    start = time.perf_counter_ns()
    run("bash", HELPER, "input.ll", "src/generated.rs")
    checked = time.perf_counter_ns()
    messages = run("cargo", "build", "--release", "--offline", "--locked",
                   "--message-format=json")
    finished = time.perf_counter_ns()
    events = [json.loads(line) for line in messages.splitlines()]
    states = [e["fresh"] for e in events if e["reason"] == "compiler-artifact"
              and e["target"]["name"] == "caller"]
    if states != [fresh]:
        raise SystemExit(f"{label}: unexpected compiler-artifact states {states}")
    print(f"{label}: source {(checked-start)/1e6:.2f} ms, "
          f"build {(finished-checked)/1e6:.2f} ms, rebuilt={int(not fresh)}")


def snapshot(file):
    stat = file.stat()
    return stat.st_ino, stat.st_mtime_ns, file.read_bytes()


def test(work):
    os.chdir(work)
    os.environ.pop("CARGO_ENCODED_RUSTFLAGS", None)
    os.environ.pop("CARGO_BUILD_TARGET", None)
    os.environ.update(CARGO_HOME=str(work / "home"), CARGO_TARGET_DIR=str(work / "target"),
                      RUSTFLAGS="-C link-arg=-fuse-ld=mold")
    Path("src").mkdir()
    Path("Cargo.toml").write_text(
        '[package]\nname="caller"\nversion="0.0.0"\nedition="2024"\npublish=false\n[workspace]\n')
    Path("src/main.rs").write_text(
        '#![forbid(unsafe_code)]\nmod generated;\n'
        'fn main() {println!("{}", generated::entry_0(&[100], 1000).unwrap());}\n')
    shutil.copyfile(ROOT / "examples/triangular.ll", "input.ll")
    run("cargo", "generate-lockfile", "--offline")
    build("cold", False)
    output = Path("src/generated.rs")
    binary = Path("target/release/caller")
    if run(binary) != b"5050\n":
        raise SystemExit("Unexpected triangular result")
    original = (snapshot(output), snapshot(binary))
    build("unchanged", True)
    source = Path("input.ll")
    source.write_bytes(b"; changed comment\n" + source.read_bytes())
    build("comment only", True)
    if original != (snapshot(output), snapshot(binary)):
        raise SystemExit("A verified hit changed the source or executable")
    if output.read_bytes() != run(os.environ["REMELT"], "emit", source, "--opt"):
        raise SystemExit("Independent byte comparison failed")

    # Same length, different bytes. A stale source must never reach Cargo.
    source.write_text(source.read_text().replace("[ 0, %entry ]", "[ 1, %entry ]"))
    replacement = run(os.environ["REMELT"], "emit", source, "--opt")
    if len(replacement) != len(original[0][2]) or replacement == original[0][2]:
        raise SystemExit("Expected a same-length source change")
    run("bash", HELPER, source, output, success=False)
    if original != (snapshot(output), snapshot(binary)):
        raise SystemExit("Stale output was overwritten")
    output.rename("previous.rs")
    build("changed after rotating stale source", False)
    if run(binary) != b"5051\n":
        raise SystemExit("Changed code did not rebuild")
    Path("linked.rs").symlink_to(output)
    run("bash", HELPER, source, "linked.rs", success=False)
    source.write_text("invalid IR")
    before = snapshot(output)
    run("bash", HELPER, source, output, success=False)
    if snapshot(output) != before:
        raise SystemExit("Invalid input changed output")


if __name__ == "__main__":
    if "REMELT" not in os.environ:
        subprocess.run(["cargo", "build", "--offline", "--locked", "--release", "--bin", "remelt"],
                       cwd=ROOT, check=True)
        target = Path(os.getenv("CARGO_TARGET_DIR", "target"))
        os.environ["REMELT"] = str((ROOT / target / "release/remelt").resolve())
    else:
        os.environ["REMELT"] = str(Path(os.environ["REMELT"]).resolve(strict=True))
    with tempfile.TemporaryDirectory() as directory:
        test(Path(directory).resolve())
