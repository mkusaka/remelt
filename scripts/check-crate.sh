#!/usr/bin/env bash
# Check the distributable source package without contacting a registry.
set -euo pipefail
cd "$(dirname "$0")/.."
if (( $# > 1 )) || [[ $# == 1 && $1 != --allow-dirty ]]; then
    echo 'Usage: bash scripts/check-crate.sh [--allow-dirty]' >&2
    exit 2
fi
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export CARGO_TARGET_DIR="$scratch/build" CARGO_NET_OFFLINE=true
cargo package --locked --offline "$@"
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml","rb"))["package"]["version"])')
name=remelt-$version
archive="$scratch/build/package/$name.crate"
python3 - "$archive" "$name" <<'PY'
import hashlib
from pathlib import Path
import sys
import tarfile

archive, name = Path(sys.argv[1]), sys.argv[2]
required = {Path(p) for p in ("LICENSE", "SECURITY.md", "README.md", "examples/triangular.ll")}
required.update(p for p in Path("src").rglob("*") if p.is_file() and p.suffix in (".rs", ".ll", ".py"))
with tarfile.open(archive) as package:
    for path in sorted(required):
        member = package.getmember(f"{name}/{path}")
        if not member.isfile() or package.extractfile(member).read() != path.read_bytes():
            sys.exit(f"package mismatch: {path}")
print(f"{len(required)} source and contract files matched, SHA256 {hashlib.sha256(archive.read_bytes()).hexdigest()}")
PY
cd "$scratch/build/package/$name"
cargo build --locked --offline --bin remelt
cli="$scratch/build/debug/remelt"
test "$("$cli" run examples/triangular.ll -- triangular 100)" = 5050
"$cli" emit examples/triangular.ll --opt -o "$scratch/triangular.rs"
cd "$scratch"
cat > main.rs <<'RS'
#![forbid(unsafe_code)]
mod triangular;
fn main() {
    assert_eq!(triangular::run("triangular", &[100], 10_000), Ok(5050));
}
RS
rustc --edition=2024 -C link-arg=-fuse-ld=mold main.rs -o check
./check
echo 'Packaged interpreter and compiled guest agree on 5050'
