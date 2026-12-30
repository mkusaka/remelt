#!/usr/bin/env bash
# Exercise indirect callbacks, bit sets and guest pointer subtraction.
set -euo pipefail
cd "$(dirname "$0")/.."
revision=0784374d561435f7c787a555aeab8ede699ed298
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fetch() {
    local path=$1 sha=$2 dest="$work/${1##*/}"
    if [[ -n ${MUSL_ROOT:-} ]]; then
        cp "$MUSL_ROOT/$path" "$dest"
    else
        curl -fsSL --max-time 60 --retry 2 \
            "https://raw.githubusercontent.com/ifduyue/musl/$revision/$path" -o "$dest"
    fi
    printf '%s  %s\n' "$sha" "$dest" | sha256sum --check --status
}
fetch src/stdlib/bsearch.c 91d170a3505dff3d9605e241122ba60d0c4e98b0d0fd6b30ee6a726f70045189
fetch src/string/strspn.c 906d82e1ffe26848e99bcc8b3179812f00a8717c44b409c1fdfd24beae2566ef
cargo build --locked --bin remelt
compiler=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
cd "$work"
cat > probe.c <<'C'
#include "bsearch.c"
#include "strspn.c"
int compare(const void *a, const void *b) {
    return *(const unsigned char *)a - *(const unsigned char *)b;
}
long locate(unsigned char *buf, size_t n, unsigned char key) {
    unsigned char *p = bsearch(&key, buf, n, 1, compare);
    return p ? p-buf : -1;
}
size_t span(unsigned char *buf, size_t offset) {
    return strspn((const char *)buf, (const char *)buf+offset);
}
C

cat > reference.c <<'C'
#include <stdio.h>
long locate(unsigned char *, size_t, unsigned char);
size_t span(unsigned char *, size_t);
int main(void) {
    unsigned char data[128];
    size_t sizes[] = {0,1,2,3,7,8,9,31,63,64,127,128};
    for (int i=0; i<128; ++i) data[i]=i*2;
    for (size_t j=0; j<sizeof sizes/sizeof *sizes; ++j)
        for (int key=0; key<256; ++key)
            printf("%ld\n", locate(data,sizes[j],key));
    for (int b=1; b<256; ++b)
        for (int n=0; n<=63; n+=7)
            for (int m=0; m<=3; ++m) {
                for (int i=0; i<n; ++i) data[i]=b;
                data[n]=0;
                data[64]=m ? b : 0;
                data[65]=m>=2 ? b%255+1 : 0;
                data[66]=m>=3 ? b : 0;
                data[67]=0;
                if (n && m>=2) data[n/2]=(b+1)%255+1;
                printf("%zu\n",span(data,64));
            }
}
C
cat > check.rs <<'RS'
fn main() {
    let mut data = [0u8;128];
    for i in 0..128 { data[i]=(i*2) as u8; }
    for n in [0,1,2,3,7,8,9,31,63,64,127,128] {
        for key in 0..=255u8 {
            let mut copy = data;
            let got = run_with_buffer("locate", &mut copy, &[n as u64, key.into()], 100000).unwrap() as i64;
            let expected = data[..n].iter().position(|&b| b==key).map_or(-1,|i| i as i64);
            assert_eq!(got,expected);
            assert_eq!(data,copy);
            println!("{got}");
        }
    }
    for b in 1..=255u8 {
        for n in (0..=63).step_by(7) {
            for m in 0..=3 {
                data[..n].fill(b);
                data[n]=0;
                data[64..68].copy_from_slice(&[
                    if m>0 {b} else {0},
                    if m>=2 {b%255+1} else {0},
                    if m>=3 {b} else {0},0]);
                if n>0 && m>=2 {data[n/2]=((u16::from(b)+1)%255+1) as u8;}
                let mut copy=data;
                let got=run_with_buffer("span",&mut copy,&[64],100000).unwrap();
                let expected=data[..n].iter().take_while(|x|data[64..64+m].contains(x)).count();
                assert_eq!(got,expected as u64);
                assert_eq!(data,copy);
                println!("{got}");
            }
        }
    }
}
RS

levels=(0 1 2 3 s z)
if [[ ${1:-} == --bench ]]; then levels=(2); fi
for level in "${levels[@]}"; do
    # Avoid glibc's inline definition of bsearch in <stdlib.h>.
    clang -D__NO_INLINE__ -fno-builtin "-O$level" -S -emit-llvm probe.c -o input.ll
    llvm-as input.ll -o /dev/null
    clang -O2 -fuse-ld=mold input.ll reference.c -o native
    ./native > expected
    for mode in default optimized; do
        flags=()
        if [[ $mode == optimized ]]; then flags+=(--opt); fi
        "$compiler" emit input.ll "${flags[@]}" -o generated.rs
        cat check.rs >> generated.rs
        rustc --edition=2024 -O -Funsafe-code -Dwarnings -C link-arg=-fuse-ld=mold generated.rs -o translated
        ./translated > actual
        cmp actual expected
        test "$(wc -l < actual)" = 13272
        echo "musl bsearch + strspn -O$level $mode passed 13272 checks"
        rm generated.rs
    done
done

if [[ ${1:-} == --bench ]]; then
    cat >> probe.c <<'C'
long batch(unsigned char *buf, size_t n, size_t count) {
    long sum=0;
    for (size_t i=0; i<count; ++i) sum+=locate(buf,n,i);
    return sum;
}
long keyed(unsigned char key, unsigned char *buf, size_t n) {
    unsigned char *p = bsearch(&key, buf, n, 1, compare);
    return p ? p-buf : -1;
}
C
    clang -O2 -D__NO_INLINE__ -fno-builtin -S -emit-llvm probe.c -o input.ll
    llvm-as input.ll -o /dev/null
    cat > timing.c <<'C'
#include <stdio.h>
#include <time.h>
long locate(unsigned char *, size_t, unsigned char);
long batch(unsigned char *, size_t, size_t);
long keyed(unsigned char, unsigned char *, size_t);
int main(int argc, char **argv) {
    unsigned char data[128];
    for (int i=0; i<128; ++i) data[i]=i*2;
    long sum=0;
    struct timespec start,end;
    clock_gettime(CLOCK_MONOTONIC, &start);
    if (argc>1 && argv[1][0]=='k') {
        for (int i=0; i<256*4096; ++i) sum+=keyed(i,data,128);
    } else if (argc>1) {
        for (int i=0; i<4096; ++i) sum+=batch(data,128,256);
    } else {
        for (int i=0; i<256*4096; ++i) sum+=locate(data,128,i);
    }
    clock_gettime(CLOCK_MONOTONIC, &end);
    printf("%ld %.4f\n", sum, ((end.tv_sec-start.tv_sec)*1e9+end.tv_nsec-start.tv_nsec)/(256*4096));
}
C
    clang -O2 -fuse-ld=mold input.ll timing.c -o native
    "$compiler" emit input.ll --opt -o timing.rs
    cat >> timing.rs <<'RS'
#[inline]
fn measure(name:&str,bytes:&mut [u8],args:&[u64;2],fuel:u64)->u64{
    #[cfg(machine)]
    let value = with_buffer(bytes,args,fuel,|m,all|execute(name,all,m));
    #[cfg(fixed)]
    let value = match name {
        "locate"=>buffer_3(bytes,args,fuel),
        "batch"=>buffer_5(bytes,args,fuel),
        _=>unreachable!(),
    };
    #[cfg(not(any(machine,fixed)))]
    let value = run_with_buffer(name,bytes,args,fuel);
    value.unwrap()
}
fn main(){
    assert_eq!(BUFFER_NAME_3, "locate");
    assert_eq!(BUFFER_NAME_5, "batch");
    assert!(direct_buffer("locate",&[],&[0,0],100).is_some());
    assert!(direct_buffer("batch",&[],&[0,0],100).is_some());
    let mut data=[0u8;128];
    for i in 0..128 { data[i]=(i*2) as u8; }
    let mut sum=0i64;
    let mode=std::env::args().nth(1);
    let keyed=mode.as_deref()==Some("keyed");
    if keyed {
        assert_eq!(BUFFER_NAME_6,"keyed");
        for key in 0..256u64 {
            let args=[key,128];
            let expected=if key%2==0 {key/2} else {u64::MAX};
            assert_eq!(direct_positioned::<1>("keyed",&data,&args,100000),Some(Ok(expected)));
            assert_eq!(search_key(&mut data,key),expected);
        }
        assert!(data.iter().enumerate().all(|(i,&b)| usize::from(b)==i*2));
    }
    let start=std::time::Instant::now();
    if keyed {
        for i in 0..256*1024 {
            sum+=search_key(&mut data,i&255) as i64;
        }
    } else if mode.is_some() {
        for _ in 0..1024 {
            sum+=measure("batch",&mut data,&[128,256],1000000) as i64;
        }
    } else {
        for i in 0..256*1024 {
            sum+=measure("locate",&mut data,&[128,i&255],100000) as i64;
        }
    }
    println!("{} {}",sum*4,start.elapsed().as_nanos() as f64/(256.0*1024.0));
}
#[inline]
fn search_key(bytes:&mut [u8],key:u64)->u64 {
    let args=[key,128];
    #[cfg(machine)]
    let value=with_buffer(bytes,&args,100000,|m,all|{
        position_buffer(all,1)?;
        execute("keyed",all,m)
    });
    #[cfg(fixed)]
    let value=buffer_at_6::<1>(bytes,&args,100000);
    #[cfg(not(any(machine,fixed)))]
    let value=run_with_buffer_at::<1>("keyed",bytes,&args,100000);
    value.unwrap()
}
RS
    consumer=(rustc --edition=2024 -O -Funsafe-code -Dwarnings -C link-arg=-fuse-ld=mold timing.rs)
    "${consumer[@]}" -o translated
    "${consumer[@]}" --cfg machine -o machine
    "${consumer[@]}" --cfg fixed -o fixed
    python3 - <<'PY'
from statistics import median
import subprocess
samples = {(name, flag): [] for name in ("native", "machine", "translated", "fixed") for flag in ("single", "batch", "keyed")}
for i in range(9):
    for name, mode in list(samples)[::(-1)**i]:
        cmd = ["./" + name] + ([] if mode == "single" else [mode])
        checksum, elapsed = subprocess.check_output(cmd, timeout=120).split()
        if int(checksum) != (sum(range(128))-128)*4096:
            raise SystemExit("unexpected binary search checksum")
        samples[name, mode].append(float(elapsed))
for name, row in samples.items():
    print(name, "ns/search min / median / max", min(row), median(row), max(row))
PY
fi
