"""Generate opt-in C11 wrappers from a trusted C header and explicit extents."""
import argparse
from collections import namedtuple
import json
import os
import tempfile
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parent
Pointer = namedtuple("Pointer", "base readonly record")
NAME = re.compile(r"[A-Za-z_][A-Za-z_0-9]*")
INTEGER = {
    "_Bool": "i1", "char": "i8", "signed char": "i8", "unsigned char": "i8",
    "short": "i16", "unsigned short": "i16", "int": "i32", "unsigned int": "i32",
    "long": "i64", "unsigned long": "i64", "long long": "i64", "unsigned long long": "i64",
}
SCALARS = {**INTEGER, "void": "v", "float": "f32", "double": "f64"}


def require(test, message):
    if not test:
        raise ValueError(message)


def unique(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, f"duplicate key {key}")
        result[key] = value
    return result


def classify(text, aliases, records=None, canonical=None):
    # Only emit Clang's validated type spellings. Reject unsupported declarators
    # rather than guessing the ABI of a callback, atomic or vector.
    text = " ".join(text.split())
    require(re.fullmatch(r"[A-Za-z_0-9 ]+\*?(?:restrict|const)?", text), f"bad type {text}")
    if records and text in records:
        word, fields = records[text]
        return text, word, fields
    # A qualifier on a pointer typedef applies to the pointer itself.
    # Keep the public spelling but use Clang's canonical parameter type
    # to distinguish const Handle from a pointer to const elements.
    expanded = canonical or text
    seen = set()
    while True:
        parts = expanded.replace("*", " * ").split()
        if "*" in parts:
            i = parts.index("*")
            base = " ".join(p for p in parts[:i] if p != "const")
            if records and base in records:
                break
        hit = next((p for p in parts if p in aliases), None)
        if not hit:
            break
        require(hit not in seen, "recursive typedef")
        seen.add(hit)
        expanded = " ".join(aliases[hit] if p == hit else p for p in parts)
    if "*" in parts:
        i = parts.index("*")
        require(all(q in ("restrict", "const") for q in parts[i+1:]), f"bad pointer {text}")
        base = " ".join(p for p in parts[:i] if p != "const")
        record = records.get(base) if records else None
        require(base in SCALARS or record, f"unsupported element type {text}")
        return text, "p", Pointer(base, "const" in parts[:i], record)
    base = " ".join(p for p in parts if p != "const")
    require(base in SCALARS, f"unsupported scalar type {text}")
    return text, SCALARS[base], False


def load_header(tree, selected):
    aliases = {}
    declarations = {}
    records, by_id = {}, {}
    for item in tree["inner"]:
        if item["kind"] == "RecordDecl" and item.get("tagUsed") == "struct":
            fields = item.get("inner", [])
            if not fields or any(f["kind"] != "FieldDecl" or f.get("isBitfield") for f in fields):
                continue
            words = [SCALARS.get(f["type"].get("desugaredQualType", f["type"]["qualType"])) for f in fields]
            if any(w in (None, "v", "i1") for w in words):
                continue
            names = [f.get("name", "") for f in fields]
            if not all(NAME.fullmatch(n) for n in names):
                continue
            layout = ("r:" + ",".join(words), names)
            by_id[item["id"]] = layout
            if item.get("name"):
                records["struct " + item["name"]] = layout
        if item["kind"] == "TypedefDecl":
            name = item["name"]
            aliases[name] = item["type"]["qualType"]
            for child in item.get("inner", []):
                tag = child.get("ownedTagDecl", {}).get("id")
                if tag in by_id:
                    records[name] = by_id[tag]
            if aliases[name] in records:
                records[name] = records[aliases[name]]
        if item["kind"] != "FunctionDecl" or item.get("name") not in selected:
            continue
        name = item["name"]
        require(not item.get("variadic") and item.get("storageClass") != "static",
                f"unsupported linkage or variadic declaration for {name}")
        require(not item.get("inline"), f"inline definition for {name}")
        result, sep, tail = item["type"]["qualType"].partition("(")
        require(sep and tail.endswith(")") and tail != ")", f"expected C prototype for {name}")
        params = [p for p in item.get("inner", []) if p["kind"] == "ParmVarDecl"]
        signature = [classify(result, aliases, records)]
        for param in params:
            ty = param["type"]
            signature.append(classify(ty["qualType"], aliases, records, ty.get("desugaredQualType")))
        require(name not in declarations or declarations[name] == signature,
                f"ambiguous prototypes for {name}")
        declarations[name] = signature
    return declarations


def check_record_calls(flags, header, declared, signatures):
    # Field widths alone cannot distinguish two scalar arguments from a
    # pair packed into a single integer or vector register. Ask Clang for
    # the effective external prototype without calling any user code.
    selected = [name for name, types in declared.items()
                if any(word.startswith("r:") for _, word, _ in types)]
    if not selected:
        return
    source = "".join(f"__typeof__(&{name}) remelt_probe_{name} = &{name};\n"
                     for name in selected)
    ir = subprocess.check_output([
        *flags, "-include", header, "-O0", "-S", "-emit-llvm", "-", "-o", "-",
    ], input=source, text=True)
    require(re.search(r'^target triple = "x86_64-[^"]*linux', ir, re.M),
            "record adapters require x86-64 Linux Clang")
    prototypes = {}
    for row in ir.splitlines():
        match = re.fullmatch(r"declare (.+?) @(\w+)\((.*)\)(?: [^()]*)?", row)
        if match and match[2] in declared:
            prototypes[match[2]] = (match[1], match[3])
    scalars = {"ptr": "p", "void": "v", "float": "f32", "double": "f64",
               **{word: word for word in INTEGER.values()}}
    for name in selected:
        error = f"Clang calling convention differs for {name}"
        require(name in prototypes, error)
        result, params = prototypes[name]
        result = re.sub(r"^(?:(?:noundef|signext|zeroext) )+", "", result)
        if result.startswith("{") and result.endswith("}"):
            fields = [scalars.get(t.strip()) for t in result[1:-1].split(",")]
            require(len(fields) == 2 and all(fields), error)
            actual = ["v", "t:" + ",".join(fields)]
        else:
            require(result in scalars, error)
            actual = [scalars[result]]
        for arg in params.split(",") if params.strip() else ():
            ty = arg.strip().split()[0]
            require(ty in scalars, error)
            passing = re.search(r"\b(sret|byval)\(", arg)
            actual.append(passing[1][0] if passing else scalars[ty])
        expected = [w[0] if w.startswith(("s:", "b:")) else w for w in signatures[name]]
        require(actual == expected, error)


def extent(expr, args):
    if type(expr) is int:
        require(0 <= expr <= 16777216, "invalid fixed extent")
        return str(expr)
    require(isinstance(expr, dict) and set(expr) == {"arg"}, "expected byte count or argument index")
    i = expr["arg"]
    require(type(i) is int and 0 <= i < len(args) and args[i][1] in INTEGER.values(),
            "extent must refer to an integer argument")
    return f"(uint64_t)a{i}"


ALIAS_HELPERS = r"""
#include <string.h>

/* Assign overlapping ranges one guest allocation. Independent objects
   keep separate IDs. Only overlapping groups need a scratch array. */
static inline void remelt_bind_prepare(const struct remelt_span *arg,
                                       struct remelt_span *view,
                                       uint8_t **scratch, size_t count) {
    uint64_t total = 0;
    size_t owner[256];
    if (count > 256) abort();
    for (size_t i = 0; i < count; ++i) {
        if (arg[i].length > UINT64_C(16777216) ||
            arg[i].length > UINTPTR_MAX - (uintptr_t)arg[i].base) abort();
        owner[i] = count;
        view[i] = arg[i];
        scratch[i] = NULL;
    }
    for (size_t i = 0; i < count; ++i) {
        if (owner[i] != count || !arg[i].base) continue;
        owner[i] = i;
        uintptr_t lo = (uintptr_t)arg[i].base, hi = lo + arg[i].length;
        int changed, merged = 0;
        do {
            changed = 0;
            for (size_t j = i+1; j < count; ++j) {
                if (owner[j] != count || !arg[j].base) continue;
                uintptr_t a = (uintptr_t)arg[j].base, b = a + arg[j].length;
                if (a != lo && (a >= hi || b <= lo)) continue;
                if (a < lo) lo = a;
                if (b > hi) hi = b;
                owner[j] = i;
                changed = merged = 1;
            }
        } while (changed);
        uint64_t span = hi - lo;
        if (span > UINT64_C(16777216) - total) abort();
        total += span;
        if (!merged) continue;
        scratch[i] = (uint8_t *)malloc(span ? span : 1);
        if (!scratch[i]) abort();
        for (size_t j = i; j < count; ++j) {
            if (owner[j] != i) continue;
            uint64_t off = (uintptr_t)arg[j].base - lo;
            memcpy(scratch[i] + off, arg[j].base, arg[j].length);
            view[j] = remelt_inout(scratch[i], span, off);
        }
    }
}

static inline void remelt_bind_commit(const struct remelt_span *arg,
                                      const struct remelt_span *view,
                                      uint8_t **scratch, size_t count) {
    /* Input-only subranges may change only where a mutable alias exists. */
    for (size_t i = 0; i < count; ++i) {
        if (arg[i].output || arg[i].base == view[i].base) continue;
        uint64_t pos = view[i].offset, end = pos + arg[i].length;
        while (pos < end) {
            uint64_t next = end, covered = pos;
            for (size_t j = 0; j < count; ++j) {
                if (view[j].base != view[i].base || !arg[j].output) continue;
                uint64_t a = view[j].offset, b = a + arg[j].length;
                if (a > pos && a < next) next = a;
                if (a <= pos && b > covered) covered = b;
            }
            if (covered > pos) { pos = covered; continue; }
            if (memcmp(view[i].base + pos, arg[i].base + (pos - view[i].offset),
                       next - pos)) abort();
            pos = next;
        }
    }
    for (size_t i = 0; i < count; ++i) {
        if (arg[i].output && arg[i].base != view[i].base)
            memcpy(arg[i].output, view[i].base + view[i].offset, arg[i].length);
    }
    for (size_t i = 0; i < count; ++i) free(scratch[i]);
}
"""


def wrapper(name, types, ir, spec, external):
    (ret, kind, result_detail), *args = types
    # Clang can combine two equal-width integers into one wider register.
    # The independent ABI probe and layout assertions must agree first.
    combined = {"r:i8,i8": "i16", "r:i16,i16": "i32", "r:i32,i32": "i64"}
    combined_result = kind in combined and ir[:1] == [combined[kind]]
    combined_args = {}
    returned = kind.startswith("r:") and not combined_result
    pair_result = returned and len(ir) > 1 and ir[1].startswith("t:")
    tag = "t:" if pair_result else "s:"
    expected = ["v", tag + kind[2:]] if returned else [combined.get(kind, kind)]
    split = set()
    for i, (_, ty, _) in enumerate(args):
        if not ty.startswith("r:"):
            expected.append(ty)
            continue
        fields = ty[2:].split(",")
        if ty in combined and ir[len(expected):len(expected)+1] == [combined[ty]]:
            combined_args[i] = combined[ty][1:]
            expected.append(combined[ty])
        elif len(fields) == 2 and ir[len(expected):len(expected)+2] == fields:
            expected.extend(fields)
            split.add(i)
        else:
            expected.append("b:" + ty[2:])
    require(expected == ir, f"C and LLVM signatures differ for {name}")
    records = returned or any(word.startswith("b:") for word in expected)
    require(isinstance(spec, dict) and not spec.keys() - {"bytes", "elements", "fuel", "result", "padding"},
            f"unknown option for {name}")
    fuel = spec.get("fuel", 1000000)
    require(type(fuel) is int and 0 <= fuel < 2**64, "fuel must fit in uint64_t")
    lengths = spec.get("bytes", {})
    elements = spec.get("elements", {})
    positions = {str(i) for i, t in enumerate(args) if t[1] == "p"}
    require(isinstance(lengths, dict) and isinstance(elements, dict)
            and lengths.keys().isdisjoint(elements) and lengths.keys() | elements.keys() == positions,
            f"provide exactly one byte or element count per pointer for {name}")
    names = ", ".join(t[0] for t in args) or "void"
    params = ", ".join(f"{t[0]} a{i}" for i,t in enumerate(args)) or "void"
    lines = [f"#ifdef {name}", f'#error "macro collision for {name}"', "#endif",
             f'_Static_assert(_Generic(&{name}, {ret} (*)({names}): 1, default: 0),',
             f'               "prototype drift for {name}");',
             f"static inline {ret} remelt_bound_{name}({params}) {{"]
    if external:
        lines[-1] = f"{ret} {name}({params}) {{"
    span_ids = {}
    values = [f"UINT64_C({fuel})"]
    padded = set()
    for pos, (text, word, fields) in enumerate(types):
        pointee = word == "p" and fields.record
        if pointee:
            text = fields.base
            word, fields = pointee
        if word.startswith("r:"):
            sizes = [int(w[1:]) // 8 for w in word[2:].split(",")]
            end = 0
            for field, size in zip(fields, sizes):
                offset = (end + size - 1) // size * size
                lines.append(f'    _Static_assert(offsetof({text}, {field}) == {offset}, "field offset drift");')
                end = offset + size
            size = (end + max(sizes) - 1) // max(sizes) * max(sizes)
            if size != sum(sizes) and not (pos == 0 and pair_result) and pos - 1 not in split:
                require(not pointee, f"padded record pointer in {name}")
                padded.add(pos)
            lines.append(f'    _Static_assert(sizeof({text}) == {size} && _Alignof({text}) == {max(sizes)}, "record layout drift");')
    if padded:
        require(spec.get("padding") == "zero", f"{name} requires explicit zero padding")
    else:
        require("padding" not in spec, f"{name} has no padded memory records")
    if returned:
        lines.append(f"    {ret} answer;")
        lines.append("    memset(&answer, 0, sizeof answer);")
        if 0 in padded:
            lines.append("    uint8_t output_bytes[sizeof answer] = {0};")
            values.append("remelt_inout(output_bytes, sizeof output_bytes, 0)")
        else:
            values.append("remelt_inout(&answer, sizeof answer, 0)")
    for i, (text, ty, detail) in enumerate(args):
        if ty == "p":
            if str(i) in elements:
                expr = elements[str(i)]
                count = extent(expr, args)
                limit = f"UINT64_C(16777216) / sizeof *a{i}"
                require(detail.base != "void", f"void elements in {name}")
                if type(expr) is int:
                    lines.append(f'    _Static_assert({count} <= {limit}, "element count exceeds staging limit");')
                else:
                    lines.append(f"    if (a{i} && {count} > {limit}) abort();")
                n = f"({count} * sizeof *a{i})"
            else:
                n = extent(lengths[str(i)], args)
            build = "remelt_input" if detail.readonly else "remelt_inout"
            lines.append(f"    struct remelt_span s{i} = a{i} ? {build}(a{i}, {n}, 0) : remelt_null();")
            span_ids[i] = len(span_ids)
            values.append(f"view[{span_ids[i]}]" if len(positions) > 1 else f"s{i}")
        elif i in combined_args:
            lines.append(f"    uint{combined_args[i]}_t word{i};")
            lines.append(f"    memcpy(&word{i}, &a{i}, sizeof word{i});")
            values.append(f"word{i}")
        elif i in split:
            values.extend(f"a{i}.{field}" for field in detail)
        elif i + 1 in padded:
            lines.append(f"    uint8_t input_bytes_{i}[sizeof a{i}] = {{0}};")
            for field in detail:
                lines.append(f"    memcpy(input_bytes_{i} + offsetof({text}, {field}), &a{i}.{field}, sizeof a{i}.{field});")
            values.append(f"remelt_input(input_bytes_{i}, sizeof a{i}, 0)")
        elif ty.startswith("r:"):
            values.append(f"remelt_input(&a{i}, sizeof a{i}, 0)")
        elif ty.startswith("i"):
            width = max(8, int(ty[1:]))
            values.append(f"(uint{width}_t)a{i}")
        else:
            values.append(f"a{i}")
    count = len(span_ids)
    if count > 1:
        init = ", ".join(f"s{i}" for i in span_ids)
        lines += [f"    struct remelt_span inputs[{count}] = {{ {init} }}, view[{count}];",
                  f"    uint8_t *scratch[{count}];",
                  f"    remelt_bind_prepare(inputs, view, scratch, {count});"]
    prefix = "remelt_host_call_" if positions or records else "remelt_call_"
    if kind == "p":
        origin = spec.get("result")
        require(type(origin) is int and str(origin) in positions, f"provide a result pointer argument for {name}")
        require(result_detail.readonly or not args[origin][2].readonly, f"{name} cannot return mutable access to a const array")
        original = f"view[{span_ids[origin]}]" if count > 1 else f"s{origin}"
        if count > 1 or records:
            prefix = "remelt_host_origin_"
            values.insert(0, "&" + original)
    result = "remelt_host_pointer" if kind == "p" else f"remelt_result_{name}"
    lines += [f"    struct {result} r = {prefix}{name}({', '.join(values)});",
              "    if (r.status != REMELT_OK) abort();"]
    if kind == "p":
        source = "base" if result_detail.readonly else "output"
        lines += [f"    {ret} answer = NULL;",
                  "    if (r.value) {",
                  f"        if (!a{origin}) abort();",
                  f"        uintptr_t base = (uintptr_t){original}.base + {original}.offset;",
                  "        if ((uintptr_t)r.value < base) abort();",
                  "        uintptr_t distance = (uintptr_t)r.value - base;",
                  f"        if (distance > s{origin}.length) abort();"]
        # An overlapping byte span can shift the alignment of a scratch
        # group. Check the reconstructed host address before the typed cast.
        qualifier = "const " if result_detail.readonly else ""
        lines.append(f"        {qualifier}uint8_t *address = s{origin}.{source} + distance;")
        if result_detail.base != "void":
            lines.append(f"        if ((uintptr_t)address % _Alignof({result_detail.base})) abort();")
        if (str(origin) in elements and result_detail.record and
                result_detail.record == args[origin][2].record):
            lines.append(f"        if (distance % sizeof *a{origin}) abort();")
        lines += [f"        answer = ({ret})address;",
                  "    }"]
    else:
        require("result" not in spec, f"{name} does not return a pointer")
    if count > 1:
        lines.append(f"    remelt_bind_commit(inputs, view, scratch, {count});")
    if 0 in padded:
        for field in result_detail:
            lines.append(f"    memcpy(&answer.{field}, output_bytes + offsetof({ret}, {field}), sizeof answer.{field});")
    if combined_result:
        lines += [f"    uint{combined[kind][1:]}_t result_word = r.value;",
                  f"    {ret} answer;",
                  "    memcpy(&answer, &result_word, sizeof answer);"]
    if kind == "p" or returned or combined_result:
        lines.append("    return answer;")
    elif kind != "v":
        lines.append(f"    return ({ret})r.value;")
    return "\n".join([*lines, "}", ""])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("header", type=Path)
    parser.add_argument("profile", type=Path)
    parser.add_argument("-I", action="append", type=Path, default=[], dest="includes")
    parser.add_argument("--clang", default="clang")
    parser.add_argument("--object", action="store_true",
                        help="emit remelt_bindings.o defining the selected symbols instead of a header")
    options = parser.parse_args()
    header = options.header.resolve(strict=True)
    require(re.fullmatch(r"[A-Za-z_0-9.+-]+", header.name), "use a plain C header basename")
    profile = json.loads(options.profile.read_text(), object_pairs_hook=unique)
    require(isinstance(profile, dict) and profile, "expected a nonempty function map")
    rows = (ROOT / "signatures.txt").read_text().splitlines()
    signatures = unique((name, types) for name, *types in (row.split() for row in rows))
    for name in profile:
        require(NAME.fullmatch(name) and not name.startswith(("remelt_", "REMELT_"))
                and name not in ("abort", "main") and name in signatures,
                f"unavailable C export {name}")
        if options.object:
            require(not name.startswith("_") and name not in (
                "malloc", "calloc", "aligned_alloc", "posix_memalign", "realloc", "free",
                "memcpy", "memmove", "memcmp", "memset", "memchr", "strlen",
            ), f"reserved runtime name {name}")
    flags = [options.clang, "-std=c11", "-x", "c", "-fno-builtin", "-Werror",
             *("-I" + str(p.resolve(strict=True)) for p in options.includes)]
    tree = json.loads(subprocess.check_output([*flags, "-fsyntax-only", "-Xclang", "-ast-dump=json", header]))
    declared = load_header(tree, profile)
    check_record_calls(flags, header, declared, signatures)
    out = ["#ifndef REMELT_BINDINGS_H", "#define REMELT_BINDINGS_H",
           f'#include "{header.name}"', '#include "remelt_host.h"', "#include <stdlib.h>",
           "#include <stddef.h>", "#include <string.h>",
           '_Static_assert(sizeof(void *) == 8 && sizeof(long) == 8, "LP64 required");', ""]
    if any(signatures[name][1:].count("p") > 1 for name in profile):
        out.append(ALIAS_HELPERS)
    for name, spec in profile.items():
        require(name in declared, f"missing C declaration for {name}")
        out.append(wrapper(name, declared[name], signatures[name], spec, options.object))
    if not options.object:
        out.extend(["#ifndef REMELT_KEEP_NAMES", *(f"#define {name} remelt_bound_{name}" for name in profile),
                    "#endif"])
    code = "\n".join([*out, "#endif", ""])
    flags += ["-I" + str(ROOT), "-I" + str(header.parent)]
    if options.object:
        with tempfile.TemporaryDirectory(dir=ROOT) as work:
            result = Path(work) / "bindings.o"
            subprocess.run([*flags, "-O2", "-fPIC", "-c", "-", "-o", result],
                           input=code, text=True, check=True)
            symbols = subprocess.check_output(
                ["nm", "--defined-only", "--extern-only", result], text=True)
            require(sorted(row.split()[-1] for row in symbols.splitlines()) == sorted(profile),
                    "object exports differ from selected names")
            os.link(result, ROOT / "remelt_bindings.o")
    else:
        subprocess.run([*flags, "-fsyntax-only", "-"], input=code, text=True, check=True)
        with (ROOT / "remelt_bindings.h").open("x") as file:
            file.write(code)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
