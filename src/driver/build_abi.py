"""Build a Linux ELF static and optional shared libraries with checked C exports."""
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


def forwarders(exports, mapping):
    # The Rust objects may have hidden ELF visibility. Refer to the original
    # symbols by their checked names and expose C functions with public linkage.
    declarations = {}
    lines = []
    for header in ("remelt.h", "remelt_host.h", "remelt_native.h", "remelt_sessions.h"):
        lines.append(f'#include "{header}"')
        for line in Path(header).read_text().splitlines():
            match = re.fullmatch(r"((?:struct )?\w+) (remelt_\w+)\(([^()]*)\);", line)
            if match:
                declarations[match[2]] = (match[1], match[3])
    for index, (key, name) in enumerate(exports.items()):
        if name not in declarations:
            sys.exit(f"No matching declaration for {name}")
        result, params = declarations[name]
        args = "" if params == "void" else ", ".join(a.split()[-1] for a in params.split(","))
        prefix = "" if result == "void" else "return "
        lines.append(f'extern {result} bridge{index}({params}) __asm__("{mapping[key]}");')
        lines.append(f"{result} {name}({params}) {{ {prefix}bridge{index}({args}); }}")
    return "\n".join(lines) + "\n"


def main():
    if sys.platform != "linux":
        sys.exit("The C ABI archive builder requires Linux and GNU binutils")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native", action="store_true",
                        help="also export direct scalar calls that abort on traps")
    parser.add_argument("--sessions", action="store_true",
                        help="also export stateful checked scalar calls")
    parser.add_argument("--shared", action="store_true",
                        help="also link libremelt.so with Clang and mold")
    args = parser.parse_args()
    os.chdir(Path(__file__).resolve().parent)
    if os.path.lexists("libremelt.a") or (args.shared and os.path.lexists("libremelt.so")):
        sys.exit("Output already exists, build in a fresh directory")
    exports = {}
    for row in Path("exports.txt").read_text().splitlines():
        match = re.fullmatch(r"([0-9]+|new|write|read|free|size|store|load) (remelt_(?:buffer_|region_)?call_[A-Za-z_0-9]+|remelt_buffer_(?:new|write|read|free|size|store|load))", row)
        if not match or (match[1], "export") in exports or match[2] in exports.values():
            sys.exit("Invalid C export list")
        exports[match[1], "export"] = match[2]
        if match[2].startswith(("remelt_buffer_call_", "remelt_region_call_")):
            exports[match[1], "span"] = "remelt_span_call_" + match[2].split("_call_", 1)[1]
        if args.native and match[2].startswith("remelt_call_"):
            exports[match[1], "native"] = match[2].replace("remelt_call_", "remelt_native_", 1)
        if args.sessions and match[2].startswith("remelt_call_"):
            exports[match[1], "session"] = match[2].replace("remelt_call_", "remelt_session_call_", 1)
    if args.sessions:
        if not any(kind == "session" for _, kind in exports):
            sys.exit("Sessions require at least one checked scalar export")
        exports["open", "session"] = "remelt_session_new"
        exports["close", "session"] = "remelt_session_free"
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
            *(["-Crelocation-model=pic"] if args.shared else []),
            *(["--cfg", "remelt_native"] if args.native else []),
            *(["--cfg", "remelt_sessions"] if args.sessions else []),
            "lib.rs", "-o", archive,
        ], check=True)
        mapping = {}
        for symbol in symbols(archive):
            m = re.fullmatch(r"_R\w+remelt_bridge_([0-9]+|new|write|read|free|size|store|load|open|close)_(export|native|session|span)(?:B\w+)?", symbol)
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
        if sorted(s for s in symbols(result) if s.startswith(("remelt_call_", "remelt_native_", "remelt_buffer_", "remelt_region_", "remelt_session_", "remelt_span_"))) != sorted(exports.values()):
            sys.exit("C symbol list does not match the generated header")
        if args.shared:
            shared = Path(work) / "result.so"
            source = Path(work) / "bridge.c"
            source.write_text(forwarders(exports, mapping))
            script = Path(work) / "exports.map"
            script.write_text("{ global: " + "; ".join(exports.values()) + "; local: *; };\n")
            subprocess.run([
                os.environ.get("CLANG", "clang"), "-fuse-ld=mold", "-shared",
                "-Wl,-z,defs,-z,relro,-z,now,-soname,libremelt.so",
                f"-Wl,--version-script={script}",
                "-std=c11", "-fPIC", "-O2", "-Werror", "-I.", source, archive,
                "-pthread", "-ldl", "-lm", "-lutil", "-lrt", "-o", shared,
            ], check=True)
            dynamic = subprocess.check_output([
                "nm", "-D", "--defined-only", "--extern-only", shared,
            ], text=True, env=dict(os.environ, LC_ALL="C"))
            if sorted(line.split()[-1] for line in dynamic.splitlines()) != sorted(exports.values()):
                sys.exit("ELF dynamic symbols do not match the generated header")
            os.link(shared, "libremelt.so")
        os.link(result, "libremelt.a")


if __name__ == "__main__":
    main()
