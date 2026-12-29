"""Build a Linux ELF static library with checked C exports."""
from pathlib import Path
import argparse
import os
import re
import subprocess
import sys
import tempfile


def symbols(archive):
    output = subprocess.check_output(
        ["nm", "--defined-only", "--extern-only", archive], text=True,
        env=dict(os.environ, LC_ALL="C"),
    )
    return [row.split()[-1] for row in output.splitlines() if " T " in row]


def main():
    if sys.platform != "linux":
        sys.exit("The C ABI archive builder requires Linux and GNU binutils")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native", action="store_true",
                        help="also export direct scalar calls that abort on traps")
    native = parser.parse_args().native
    os.chdir(Path(__file__).resolve().parent)
    exports = {}
    for row in Path("exports.txt").read_text().splitlines():
        match = re.fullmatch(r"([0-9]+|new|write|read|free) (remelt_(?:buffer_)?call_[A-Za-z_0-9]+|remelt_buffer_(?:new|write|read|free))", row)
        if not match or (match[1], "export") in exports or match[2] in exports.values():
            sys.exit("Invalid C export list")
        exports[match[1], "export"] = match[2]
        if native and match[2].startswith("remelt_call_"):
            exports[match[1], "native"] = match[2].replace("remelt_call_", "remelt_native_", 1)
    if not exports:
        sys.exit("Empty C export list")
    with tempfile.TemporaryDirectory(dir=".") as work:
        archive = Path(work) / "input.a"
        # Keep externally callable definitions without attaching unsafe
        # symbol attributes to Rust source. Pin v0 and check every name.
        subprocess.run([
            "rustc", "--edition=2024", "--crate-name=remelt_c", "--crate-type=staticlib",
            "-Funsafe-code", "-O", "-Ccodegen-units=1", "-Clink-dead-code=yes",
            "-Csymbol-mangling-version=v0", "-Clink-arg=-fuse-ld=mold",
            *(["--cfg", "remelt_native"] if native else []),
            "lib.rs", "-o", archive,
        ], check=True)
        mapping = {}
        for symbol in symbols(archive):
            m = re.fullmatch(r"_R\w+remelt_bridge_([0-9]+|new|write|read|free)_(export|native)(?:B\w+)?", symbol)
            if m:
                if m.groups() not in exports or m.groups() in mapping:
                    sys.exit("Unexpected or duplicate Rust bridge symbol")
                mapping[m.groups()] = symbol
        if mapping.keys() != exports.keys():
            sys.exit("Missing Rust bridge symbol, check rustc mangling")
        names = Path(work) / "rename.txt"
        names.write_text("".join(f"{mapping[i]} {name}\n" for i, name in exports.items()))
        result = Path(work) / "result.a"
        subprocess.run(["objcopy", f"--redefine-syms={names}", archive, result], check=True)
        if sorted(s for s in symbols(result) if s.startswith(("remelt_call_", "remelt_native_", "remelt_buffer_"))) != sorted(exports.values()):
            sys.exit("C symbol list does not match the generated header")
        os.link(result, "libremelt.a")


if __name__ == "__main__":
    main()
