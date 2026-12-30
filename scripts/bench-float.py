"""Compare ordered reductions and float predicates using identical guest IR."""
import os
from pathlib import Path
import resource
from statistics import median
import subprocess
import sys
import tempfile

IR = """
declare float @llvm.vector.reduce.fadd.v4f32(float, <4 x float>)
declare double @llvm.vector.reduce.fmul.v4f64(double, <4 x double>)
define float @sum(float %x) {
  %r = call float @llvm.vector.reduce.fadd.v4f32(float %x, <4 x float> <float 1.0, float -16777216.0, float 1.0, float 2.0>)
  ret float %r
}
define double @product(double %x) {
  %r = call double @llvm.vector.reduce.fmul.v4f64(double %x, <4 x double> <double -3.0, double 0.5, double 1.25, double -4.0>)
  ret double %r
}
define float @neg(float %x) {
  %r = fneg float %x
  ret float %r
}
define i1 @lt(double %x, double %y) {
  %r = fcmp olt double %x, %y
  ret i1 %r
}
"""

C = r"""
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <inttypes.h>
extern float sum(float), neg(float);
extern double product(double);
extern _Bool lt(double,double);
int main(int argc, char **argv) {
    uint32_t s = strtoul(argv[1],0,10);
    uint64_t total = 0;
    for (int i=0; i<4000000; ++i) {
        s = s*1664525u+1013904223u;
        float x = (int)(s >> 8)-8388608;
        double y = (int)(s & 16777215)-8388608;
        float a; uint64_t b;
        if (argc==2) {
            a=sum(x); double p=product(y); memcpy(&b,&p,8);
        } else {
            a=neg(x); b=lt(x,y);
        }
        uint32_t bits; memcpy(&bits,&a,4);
        total = ((total<<7)|(total>>57)) ^ bits ^ (b*31);
    }
    printf("%" PRIu64 "\n",total);
}
"""

RUST = """
#![forbid(unsafe_code)]
#[inline(never)]
fn sum(x:f32)->f32 { f32::from_bits(guest::entry_0(&[x.to_bits().into()],5).unwrap() as u32) }
#[inline(never)]
fn product(x:f64)->f64 { f64::from_bits(guest::entry_1(&[x.to_bits()],5).unwrap()) }
#[inline(never)]
fn neg(x:f32)->f32 { f32::from_bits(guest::entry_2(&[x.to_bits().into()],2).unwrap() as u32) }
#[inline(never)]
fn lt(x:f64,y:f64)->bool { guest::entry_3(&[x.to_bits(),y.to_bits()],2).unwrap()!=0 }
fn main() {
    let mut s:u32=std::env::args().nth(1).unwrap().parse().unwrap();
    let reductions=std::env::args().len()==2;
    let mut total=0u64;
    for _ in 0..4000000 {
        s=s.wrapping_mul(1664525).wrapping_add(1013904223);
        let x=((s>>8) as i32-8388608) as f32;
        let y=((s&16777215) as i32-8388608) as f64;
        let (a,b)=if reductions {(sum(x),product(y).to_bits())} else {(neg(x),u64::from(lt(x.into(),y)))};
        total=total.rotate_left(7)^u64::from(a.to_bits())^b.wrapping_mul(31);
    }
    println!("{total}");
}
"""


def cpu():
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return r.ru_utime + r.ru_stime


def run(before, after):
    Path("input.ll").write_text(IR)
    Path("main.c").write_text(C)
    Path("main.rs").write_text(RUST)
    subprocess.check_call(["clang", "-O3", "-ffp-contract=off", "-fuse-ld=mold",
                           "input.ll", "main.c", "-o", "native"])
    rust = ["rustc", "--edition=2024", "-O", "-Dwarnings", "-C", "link-arg=-fuse-ld=mold"]
    for label, binary in [("before", before), ("after", after)]:
        subprocess.check_call([binary, "emit", "input.ll", "--opt", "-o", label+".rs"])
        lib = "lib"+label+".rlib"
        subprocess.check_call(rust + ["--crate-type=rlib", "--crate-name=guest", label+".rs", "-o", lib])
        subprocess.check_call(rust + ["main.rs", "--extern", "guest="+lib, "-o", label])
    for case, extra in [("sum+product", []), ("neg+lt", ["compare"])]:
        samples = {name: [] for name in ("native", "before", "after")}
        for i in range(10):
            reference = None
            for name in list(samples)[::(-1)**i]:
                start = cpu()
                checksum = subprocess.check_output(["./"+name, str(i+13), *extra], timeout=240)
                elapsed = cpu()-start
                if reference is not None and reference != checksum:
                    raise RuntimeError(f"checksum mismatch: {case} {i} {name}")
                reference = checksum
                if i:
                    samples[name].append(elapsed*1e9/4000000)
        for name, rows in samples.items():
            print(case, name, "CPU ns/pair (min, median, max)",
                  *(round(x, 3) for x in [min(rows), median(rows), max(rows)]))


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("usage: bench-float.py BASE_REMELT CURRENT_REMELT")
    binaries = [Path(x).resolve() for x in sys.argv[1:]]
    with tempfile.TemporaryDirectory() as temp:
        os.chdir(temp)
        run(*binaries)
