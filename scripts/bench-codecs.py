"""Optional Linux compression benchmarks with pinned upstream inputs."""
from hashlib import sha256
from pathlib import Path
import resource
import struct
from statistics import median
import subprocess
import sys
import tempfile

C = r"""
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef ZLIB_CODEC
#include "zlib.h"
#else
#include "lz4.h"
#endif
enum { N=4096, CAP=8192 };
static unsigned char raw[N], packed[CAP], out[CAP];
static int encode(unsigned char *dst) {
#ifdef ZLIB_CODEC
    unsigned long n=CAP;
    return compress2(dst,&n,raw,N,1) == Z_OK ? (int)n : -1;
#else
    return LZ4_compress_default((const char*)raw,(char*)dst,N,CAP);
#endif
}
static int decode(int size) {
#ifdef ZLIB_CODEC
    unsigned long n=N;
    return uncompress(out,&n,packed,size) == Z_OK ? (int)n : -1;
#else
    return LZ4_decompress_safe((const char*)packed,(char*)out,size,N);
#endif
}
int main(int argc,char **argv) {
    unsigned x=73;
    for(unsigned i=0; i<N; ++i) {
        x=x*1664525u+1013904223u;
        raw[i]=(i%64<16) ? x>>24 : i%19;
    }
    int size=encode(packed);
    if(size<=0 || size>CAP || decode(size)!=N || memcmp(out,raw,N)) return 1;
    if(argc==1) {
        fwrite(raw,1,N,stdout);
        fwrite(packed,1,size,stdout);
        return ferror(stdout);
    }
    if(argc!=3) return 2;
    int compress=!strcmp(argv[1],"encode");
    int rounds=atoi(argv[2]), expected=compress ? size : N;
    for(int i=0;i<rounds;++i) {
        int got=compress ? encode(out) : decode(size);
        if(got!=expected) return 3;
    }
    fwrite(out,1,expected,stdout);
    return ferror(stdout);
}
"""

RUST = r"""
fn main() {
    use RegionArg::{Offset,Scalar};
    let fixture=include_bytes!("fixture");
    let (raw,packed)=fixture.split_at(4096);
    let compress=std::env::args().nth(1).unwrap()=="encode";
    let rounds: usize=std::env::args().nth(2).unwrap().parse().unwrap();
    let (src,expected,capacity)=if compress {(raw,packed,8192u64)}else{(packed,raw,4096u64)};
    let mut data=vec![0xa5;16416];
    data[16..16+src.len()].copy_from_slice(src);
    let mut args=if ZLIB {
        vec![Offset(8208),Offset(0),Offset(16),Scalar(src.len() as u64)]
    }else{
        vec![Offset(16),Offset(8208),Scalar(src.len() as u64),Scalar(capacity)]
    };
    let name=match (ZLIB,compress) {
        (true,true)=>{args.push(Scalar(1));"compress2"},
        (true,false)=>"uncompress",
        (false,true)=>"LZ4_compress_default",
        (false,false)=>"LZ4_decompress_safe",
    };
    for _ in 0..rounds {
        data[..8].copy_from_slice(&capacity.to_le_bytes());
        let result=run_with_region(name,&mut data,&args,250_000_000).unwrap();
        let size=if ZLIB {
            assert_eq!(result,0);
            u64::from_le_bytes(data[..8].try_into().unwrap())
        }else{result};
        assert_eq!(size,expected.len() as u64);
    }
    assert_eq!(&data[16..16+src.len()],src);
    assert_eq!(&data[8208..8208+expected.len()],expected);
    std::io::Write::write_all(&mut std::io::stdout(),expected).unwrap();
}
"""


def check(path, digest):
    if sha256(path.read_bytes()).hexdigest() != digest:
        sys.exit(f"digest mismatch for {path.name}")


def cpu():
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return r.ru_utime + r.ru_stime


def benchmark(root, zlib, source, compilers):
    def run(*args):
        subprocess.run(args, cwd=root, check=True)

    if zlib:
        archive = root / "zlib.tar.gz"
        archive.write_bytes(source.read_bytes())
        check(archive, "17e88863f3600672ab49182f217281b6fc4d3c762bde361935e436a95214d05c")
        run("tar", "-xzf", archive)
        root = root / "zlib-1.3.1"
        units = "compress uncompr deflate trees inflate inftrees inffast adler32 crc32 zutil".split()
        for unit in units:
            run("clang", "-Oz", "-fno-vectorize", "-fno-slp-vectorize", "-emit-llvm", "-c", unit+".c", "-o", unit+".bc")
        run("llvm-link", "-S", *(s+".bc" for s in units), "-o", "linked.ll")
        names = "compress2,uncompress"
        native = ["-DZLIB_CODEC", *(s+".c" for s in units)]
    else:
        for name, digest in [
            ("lz4.c", "9396f7de527bc8435de9c7569fb7998e56545a84b4f3c2d808c0235c01774539"),
            ("lz4.h", "26b82efc53d1570f3b54eef02e9c4764c1ad374ff03cac04e2ced5ea4d4c552f"),
        ]:
            (root/name).write_bytes((source/name).read_bytes())
            check(root/name, digest)
        run("clang", "-Os", "-fno-vectorize", "-fno-slp-vectorize", "-S",
            "-emit-llvm", "lz4.c", "-o", "linked.ll")
        names = "LZ4_compress_default,LZ4_decompress_safe"
        native = ["lz4.c"]

    (root/"driver.c").write_text(C)
    run("clang", "-O3", "-fuse-ld=mold", "driver.c", *native, "-o", "native")
    fixture = subprocess.check_output([root/"native"], cwd=root)
    (root/"fixture").write_bytes(fixture)
    print("raw bytes", 4096, "packed bytes", len(fixture)-4096, flush=True)
    run("opt", "-S", "-passes=internalize,globaldce",
        "-internalize-public-api-list="+names, "linked.ll", "-o", "reachable.ll")
    order = ["native"]
    for label, compiler in zip(["baseline", "candidate"], compilers):
        flags = ["--zero-malloc"] if zlib else []
        code = subprocess.check_output([compiler, "emit", "reachable.ll", "--opt", *flags],
                                       cwd=root, text=True)
        (root/"generated.rs").write_text(code+"\nconst ZLIB:bool="+str(zlib).lower()+";\n"+RUST)
        run("rustc", "--edition=2024", "-Funsafe-code", "-Dwarnings", "-O",
            "-Clink-arg=-fuse-ld=mold", "-Ccodegen-units=16" if zlib else "-Ccodegen-units=1", "-Cpanic=abort",
            "generated.rs", "-o", label)
        order.append(label)

    for mode, expected in [("encode", fixture[4096:]), ("decode", fixture[:4096])]:
        samples = {name: [] for name in order}
        for _ in range(12):
            for name in order:
                if name == "native":
                    n = 2048 if zlib else 16384
                else:
                    n = 8 if zlib else 128
                start = cpu()
                data = subprocess.check_output([root/name, mode, str(n)], cwd=root, timeout=180)
                samples[name].append((cpu()-start)*1e6/n)
                if data != expected:
                    sys.exit(f"{mode} {name}: output mismatch")
            order.append(order.pop(0))
        for name, row in samples.items():
            print(mode, name, "CPU us/call min/median/max",
                  *(round(t, 3) for t in (min(row), median(row), max(row))), flush=True)


if __name__ == "__main__":
    if sys.platform != "linux" or sys.byteorder != "little" or struct.calcsize("L") != 8:
        sys.exit("requires little-endian Linux with 64-bit unsigned long")
    if len(sys.argv) not in (4, 5) or sys.argv[1] not in ("lz4", "zlib"):
        sys.exit("bench-codecs.py lz4|zlib LZ4_DIR|ZLIB_ARCHIVE BASELINE [CANDIDATE]")
    inputs, *binaries = [Path(x).resolve() for x in sys.argv[2:]]
    with tempfile.TemporaryDirectory() as tmp:
        benchmark(Path(tmp), sys.argv[1] == "zlib", inputs, binaries)
