"""Guard cargo-mutants filters in normal CI, outside the mutated test binary."""

from hashlib import sha256
from pathlib import Path
import re
import tomllib

# See docs/ci.md. Hash the complete allocation, lookup, copy, load, store
# and mask implementations, not just the lines with optimized branches.
MEMORY_SHA256 = "81311f414d0b8e471a22d88c564a4ba9f5b4c75789e259054a973c9b6b46dc9d"

# cargo-mutants 27.1.0 names, with current locations in src/runtime.rs.
REVIEWED = (
    "364:48: replace >> with << in Machine::copy",
    "382:36: replace match guard n == 16 with false in Machine::copy",
    "514:13: delete match arm (8, [a]) in Machine::load",
    "515:13: delete match arm (16, [a, b]) in Machine::load",
    "516:13: delete match arm (32, [a, b, c, d]) in Machine::load",
    "519:13: delete match arm (64, [a, b, c, d, e, f, g, h]) in Machine::load",
    "546:21: delete match arm 8 in Machine::store",
    "547:21: delete match arm 16 in Machine::store",
    "548:21: delete match arm 32 in Machine::store",
    "549:21: delete match arm 64 in Machine::store",
)


def review(source, config):
    lines = source.splitlines(keepends=True)
    memory = "".join(lines[:572] + lines[740:766])
    if sha256(memory.encode()).hexdigest() != MEMORY_SHA256:
        raise ValueError("Review runtime memory equivalences and locations in docs/ci.md")
    # Rust regex does not need spaces escaped. All pattern syntax must be
    # generated here, so even one wildcard or extra option fails review.
    exact = ["^" + re.escape("src/runtime.rs:" + name).replace(r"\ ", " ") + "$"
             for name in REVIEWED]
    if tomllib.loads(config) != {"exclude_re": exact}:
        raise ValueError("Unexpected .cargo/mutants.toml settings, see docs/ci.md")


if __name__ == "__main__":
    root = Path(__file__).resolve().parents[1]
    review((root / "src/runtime.rs").read_text(), (root / ".cargo/mutants.toml").read_text())


def replay(source):
    """Compare values, traps, fuel and final bytes with each reviewed edit."""
    import os
    import subprocess
    import tempfile

    lines = source.splitlines(keepends=True)
    spans = {516: 518, 519: 530}
    edits = {364: ("src >> 32", "src << 32"), 382: ("n == 16", "false")}
    observations = Path(__file__).with_name("mutation_observations.rs").read_text()
    modules = ["#![forbid(unsafe_code)]", "#![allow(dead_code, unused_variables)]",
               "mod baseline {", source, observations, "}"]
    main = ["fn main() {", "let expected = baseline::observe();",
            "assert_eq!(expected.len(), 41788);"]
    for name in REVIEWED:
        line = int(name.split(":")[0])
        changed = lines.copy()
        if line in edits:
            old, new = edits[line]
            if changed[line - 1].count(old) != 1:
                raise ValueError(name)
            changed[line - 1] = changed[line - 1].replace(old, new)
        else:
            del changed[line - 1:spans.get(line, line)]
        modules.extend([f"mod m{line} {{", "".join(changed), observations, "}"])
        main.extend([f"let actual = m{line}::observe();",
                     "assert_eq!(actual.len(), expected.len());",
                     "for (i, (a, b)) in actual.iter().zip(&expected).enumerate() {",
                     f'assert_eq!(a, b, "line {line}, observation {{i}}");', "}"])
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        (work / "replay.rs").write_text("\n".join(modules + main + ["}"]))
        subprocess.run(["rustc", "--edition=2024", "replay.rs",
                        *os.environ.get("RUSTFLAGS", "").split()], cwd=work, check=True)
        subprocess.run([str(work / "replay")], cwd=work, check=True, timeout=30)
    print(f"{len(REVIEWED)} reviewed changes matched 41,788 observations each")
