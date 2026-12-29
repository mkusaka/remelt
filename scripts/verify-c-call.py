"""Compare one integer invocation through an emitted C archive and the interpreter."""
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def run(work, name, command):
    # Reserve stdout for the independently verified numeric result.
    result = subprocess.run(command, cwd=work, stdout=subprocess.PIPE,
                            stderr=subprocess.DEVNULL, check=False)
    if result.returncode:
        raise SystemExit(f"Failed to {name}")
    return result.stdout


def consumer(header, name, numbers):
    # Match only Remelt's generated unsigned signatures. No header text or
    # arbitrary command-line expression is copied into a C expression.
    result = f"struct remelt_result_{name}"
    fields = None
    args = None
    for line in header.splitlines():
        if line.startswith(result + " { "):
            fields = line[len(result):]
        prefix = f"{result} remelt_call_{name}("
        if line.startswith(prefix) and line.endswith(");"):
            args = line[len(prefix):-2].split(", ")
    if not fields or not args or args[0] != "uint64_t fuel" or len(args) != 1 + len(numbers):
        raise SystemExit("Expected a public scalar function with matching argument count")
    if not re.fullmatch(r" \{ uint32_t status;( uint(?:8|16|32|64)_t value;)? \};", fields):
        raise SystemExit("Expected an integer or void result")
    values = []
    for i, (arg, number) in enumerate(zip(args[1:], numbers)):
        match = re.fullmatch(r"(uint(?:8|16|32|64)_t) a" + str(i), arg)
        if not match:
            raise SystemExit("Expected integer parameters")
        values.append(f"({match[1]})UINT64_C({number})")
    with_fuel = ", ".join(["UINT64_C(1000000)", *values])
    direct = f"REMELT_SYMBOL_{name}({', '.join(values)})"
    checks = f"""
    uint64_t answer = a.value;
    if (answer != b.value || answer != {direct}) return 1;"""
    if fields == " { uint32_t status; };":
        checks = f"uint64_t answer = 0; {direct};"
    return f"""#include "remelt_sessions.h"
#include "remelt_aliases.h"
#include <inttypes.h>
#include <stdio.h>
int main(void) {{
    {result} a = remelt_call_{name}({with_fuel});
    if (a.status != REMELT_OK) return 1;
    uint64_t id = remelt_session_new();
    if (!id) return 1;
    {result} b = remelt_session_call_{name}(id, {with_fuel});
    if (remelt_session_free(id) != REMELT_OK || b.status != REMELT_OK) return 1;
    {checks}
    printf("%" PRIu64 "\\n", answer);
    return 0;
}}
"""


def main():
    if len(sys.argv) < 4:
        raise SystemExit("Expected a CLI executable, module, function and optional integer arguments")
    cli, module, name, *args = sys.argv[1:]
    if not re.fullmatch(r"[A-Za-z0-9_]+", name):
        raise SystemExit("Expected a C export name")
    if any(not re.fullmatch("[0-9]{1,20}", s) or int(s) >= 1 << 64 for s in args):
        raise SystemExit("Expected unsigned decimal 64-bit arguments")
    cli = str(Path(cli).resolve(strict=True))
    module = str(Path(module).resolve(strict=True))
    with tempfile.TemporaryDirectory() as work:
        answer = run(work, "interpret module",
                     [cli, "run", module, "--fuel", "1000000", "--", name, *args])
        if not re.fullmatch(rb"[0-9]{1,20}\n", answer):
            raise SystemExit("Expected an integer interpreter result")
        run(work, "emit C package", [cli, "emit", module, "--opt", "--emit", "c-abi", "-o", "package"])
        header = (Path(work) / "package/remelt.h").read_text()
        (Path(work) / "consumer.c").write_text(consumer(header, name, list(map(int, args))))
        run(work, "build C archive", [sys.executable, "-I", "-B", "package/build.py", "--sessions", "--native"])
        run(work, "link C consumer", ["clang", "-std=c11", "-Wall", "-Wextra", "-Werror",
                                      "-fuse-ld=mold", "-Ipackage", "consumer.c", "package/libremelt.a",
                                      "-pthread", "-ldl", "-lm", "-o", "consumer"])
        observed = run(work, "execute C consumer", ["./consumer"])
        if answer != observed:
            raise SystemExit("C and interpreter results differ")
        sys.stdout.buffer.write(answer)


if __name__ == "__main__":
    main()
