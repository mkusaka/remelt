"""Run from compat-records.sh --bench with verified upstream sources."""
from pathlib import Path
import json
import resource
import statistics
import subprocess
import sys
import time

CLIENT = r"""
#define _POSIX_C_SOURCE 200809L
#include <assert.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#ifdef COUNT
static uint64_t allocations;
void *__real_malloc(size_t);
void *__real_calloc(size_t, size_t);
void *__real_realloc(void *, size_t);
void *__wrap_malloc(size_t n) { ++allocations; return __real_malloc(n); }
void *__wrap_calloc(size_t n,size_t s) { ++allocations; return __real_calloc(n,s); }
void *__wrap_realloc(void *p,size_t n) { ++allocations; return __real_realloc(p,n); }
#endif
static uint64_t now(void) {
    struct timespec ts;
    assert(clock_gettime(CLOCK_PROCESS_CPUTIME_ID,&ts) == 0);
    return UINT64_C(1000000000) * ts.tv_sec + ts.tv_nsec;
}
int main(void) {
    const int count = 150000;
    uint64_t hash = 0;
    uint64_t start = now();
#ifdef COUNT
    allocations = 0;
#endif
    for (int i=0; i<count; ++i) {
        ldiv_t r = ldiv((long)i * 1000000007 - 10000000031L, 97 + i % 19);
        hash = hash * 31 + (uint64_t)r.quot + (uint64_t)r.rem;
    }
#ifdef COUNT
    printf("%" PRIu64 " %.4f\n",hash,(double)allocations / count);
#else
    printf("%" PRIu64 " %.4f\n",hash,(double)(now()-start) / count);
#endif
}
"""


def child_cpu():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def compile_step(stats, name, *args):
    cpu, start = child_cpu(), time.perf_counter()
    subprocess.run(args, check=True)
    stats[name + "_wall_ms"] = round(1000 * (time.perf_counter() - start), 2)
    stats[name + "_cpu_ms"] = round(1000 * (child_cpu() - cpu), 2)


def build(name, compiler):
    stats = {}
    if compiler:
        package = Path(name)
        compile_step(stats, "translation", compiler, "emit", "ordered.ll", "--emit", "c-abi",
                     "--opt", "-o", package)
        compile_step(stats, "bindings", sys.executable, package / "bindings.py", "order.h",
                     "selection.json", "--object")
        compile_step(stats, "archive", sys.executable, package / "build.py")
        stats["source_bytes"] = (package / "lib.rs").stat().st_size
        stats["archive_bytes"] = (package / "libremelt.a").stat().st_size
        objects = [package / "remelt_bindings.o", package / "libremelt.a"]
    else:
        objects = ["ldiv.bc"]
    link = ["clang", "-fuse-ld=mold", "-pthread", "-ldl", "-lm"]
    compile_step(stats, "link", *link, "timed.o", *objects, "-o", name + ".bin")
    subprocess.run([*link, "-Wl,--wrap=malloc,--wrap=calloc,--wrap=realloc", "counted.o",
                    *objects, "-o", name + ".count"], check=True)
    return stats


def run(name, extension, expected):
    checksum, result = subprocess.check_output(["./" + name + extension], text=True).split()
    if checksum != expected:
        sys.exit("record benchmark checksum mismatch")
    return float(result)


def main(compiler, baseline, level):
    Path("selection.json").write_text('{"ldiv":{}}')
    Path("bench.c").write_text(CLIENT)
    flags = ["clang", "-O2", "-std=c11", "-fno-builtin", "-c", "bench.c"]
    subprocess.run([*flags, "-o", "timed.o"], check=True)
    subprocess.run([*flags, "-DCOUNT", "-o", "counted.o"], check=True)
    programs = {"native": ""}
    if baseline:
        programs["baseline"] = baseline
    programs["candidate"] = compiler
    results = {name: build(name, path) for name, path in programs.items()}
    expected = subprocess.check_output(["./native.bin"], text=True).split()[0]
    samples = {name: [] for name in programs}
    for name in programs:
        run(name, ".bin", expected)
        results[name]["allocations_per_call"] = run(name, ".count", expected)
    for index in range(7):
        for name in reversed(programs) if index % 2 else programs:
            samples[name].append(run(name, ".bin", expected))
    for name in programs:
        results[name]["median_cpu_ns_per_call"] = statistics.median(samples[name])
        results[name]["samples_cpu_ns_per_call"] = samples[name]
    print(json.dumps({"clang": level, "calls": 150000, "checksum": expected,
                      "results": results}, indent=2))


if __name__ == "__main__":
    main(*sys.argv[1:])
