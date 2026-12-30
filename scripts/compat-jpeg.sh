#!/usr/bin/env bash
# Exercise the portable 8-bit, integer forward and inverse transforms.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/compare-guest.sh
: "${CLANG:=clang}" "${LLVM_LINK:=llvm-link}" "${OPT:=opt}" "${JPEG_OPT:=s}"
if [[ -n ${JPEG_ARCHIVE:-} ]]; then JPEG_ARCHIVE=$(realpath "$JPEG_ARCHIVE"); fi
case ${1:-} in
    --all) modes=(--interpret --whole --opt);;
    --interpret|--whole|--opt) modes=("$1");;
    *) echo 'Use --all, --interpret, --whole or --opt' >&2; exit 2;;
esac
case $JPEG_OPT in 0|1|2|3|s|z) ;; *) echo 'Invalid JPEG_OPT' >&2; exit 2;; esac
case ${JPEG_ALL_SCALES:=0} in 0|1) ;; *) echo 'Invalid JPEG_ALL_SCALES' >&2; exit 2;; esac
export JPEG_ALL_SCALES
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
if [[ -n ${JPEG_ARCHIVE:-} ]]; then
    cp "$JPEG_ARCHIVE" jpeg.tgz
else
    curl -fsSL --retry 2 --max-time 120 https://codeload.github.com/libjpeg-turbo/libjpeg-turbo/tar.gz/refs/tags/3.1.1 -o jpeg.tgz
fi
echo '304165ae11e64ab752e9cfc07c37bfdc87abd0bfe4bc699e59f34036d9c84f72  jpeg.tgz' | sha256sum -c --status
tar -xzf jpeg.tgz libjpeg-turbo-3.1.1/src
src=libjpeg-turbo-3.1.1/src
# Supply build configuration headers separately from the upstream sources.
cat >jconfig.h <<'C'
#define JPEG_LIB_VERSION 62
#define LIBJPEG_TURBO_VERSION 3.1.1
#define LIBJPEG_TURBO_VERSION_NUMBER 3001001
#define BITS_IN_JSAMPLE 8
#define MEM_SRCDST_SUPPORTED 1
C
cat >jconfigint.h <<'C'
#define INLINE inline
#define HIDDEN
#define THREAD_LOCAL _Thread_local
#define SIZEOF_SIZE_T __SIZEOF_SIZE_T__
C
cat >client.c <<'C'
#define JPEG_INTERNALS
#include "jinclude.h"
#include "jpeglib.h"
#include "jdct.h"
_Static_assert(sizeof(DCTELEM)==4 && sizeof(JCOEF)==2, "portable integer sizes");
unsigned forward(unsigned char *data, unsigned fast) {
    DCTELEM block[64];
    for (unsigned i=0;i<64;i++) block[i]=(int)data[i]-128;
    if (fast) jpeg_fdct_ifast(block);
    else jpeg_fdct_islow(block);
    memcpy(data+128,block,sizeof block);
    return sizeof block;
}
unsigned inverse(unsigned char *data, unsigned mode) {
    struct jpeg_decompress_struct info;
    jpeg_component_info component;
    JCOEF block[64];
    ISLOW_MULT_TYPE quant[64];
    IFAST_MULT_TYPE scaled[64];
    JSAMPLE range[128+1024];
    JSAMPROW rows[16];
    memcpy(block,data,sizeof block);
    for (unsigned i=0;i<64;i++) {
        quant[i]=1+(i&3);
        scaled[i]=quant[i]<<IFAST_SCALE_BITS;
    }
    component.dct_table=mode ? quant : scaled;
    // Masked 10-bit signed values, recentered and clamped to 8 bits.
    for (int i=0;i<1024;i++) {
        int x=(i<512 ? i : i-1024)+128;
        range[128+i]=x<0 ? 0 : x>255 ? 255 : x;
    }
    info.sample_range_limit=range;
    unsigned size=mode ? mode : 8;
    if (size>16) return 0;
    for (unsigned i=0;i<size;i++) rows[i]=data+128+size*i;
    switch (mode) {
        case 0: jpeg_idct_ifast(&info,&component,block,rows,0); break;
        case 1: jpeg_idct_1x1(&info,&component,block,rows,0); break;
        case 2: jpeg_idct_2x2(&info,&component,block,rows,0); break;
        case 4: jpeg_idct_4x4(&info,&component,block,rows,0); break;
        case 8: jpeg_idct_islow(&info,&component,block,rows,0); break;
#if JPEG_ALL_SCALES
#define SCALE(n) case n: jpeg_idct_##n##x##n(&info,&component,block,rows,0); break
        SCALE(3); SCALE(5); SCALE(6); SCALE(7);
        SCALE(9); SCALE(10); SCALE(11); SCALE(12);
        SCALE(13); SCALE(14); SCALE(15); SCALE(16);
#undef SCALE
#endif
        default: return 0;
    }
    return size*size;
}
C
units=("$src/jfdctint.c" "$src/jidctint.c" "$src/jfdctfst.c" "$src/jidctfst.c" "$src/jidctred.c" client.c)
for file in "${units[@]}"; do
    "$CLANG" "-DJPEG_ALL_SCALES=$JPEG_ALL_SCALES" -I. -I"$src" "-O$JPEG_OPT" -fno-vectorize -fno-slp-vectorize -emit-llvm -c "$file"
done
"$LLVM_LINK" jfdctint.bc jidctint.bc jfdctfst.bc jidctfst.bc jidctred.bc client.bc -o linked.bc
"$OPT" -S -passes=internalize,globaldce -internalize-public-api-list=forward,inverse linked.bc -o linked.ll
cat >native.c <<'C'
#include <stdint.h>
#include <stdio.h>
#include <string.h>
unsigned forward(unsigned char *, unsigned);
unsigned inverse(unsigned char *, unsigned);
static uint32_t state=1234567;
static unsigned next(void) {
    state=state*1664525u+1013904223u;
    return state>>24;
}
int main(void) {
    const unsigned args[]={
        0,8,1,0,4,2,1,
#if JPEG_ALL_SCALES
        3,5,6,7,9,10,11,12,13,14,15,16,
#endif
    };
    for (unsigned kernel=0;kernel<sizeof args/sizeof args[0];kernel++) for (unsigned i=0;i<96;i++) {
        unsigned mode=kernel!=0 && kernel!=2;
        unsigned arg=args[kernel];
        unsigned char data[400],original[400];
        memset(data,0xa5,sizeof data);
        for (unsigned j=0;j<64;j++) {
            unsigned checker=(j^(j>>3))&1;
            if (!mode) {
                unsigned v=i<3 ? (unsigned[]){0,128,255}[i] :
                    i==3 ? checker*255 : i==4 ? 4*j :
                    i==5 ? 32*(j&7) : i==6 ? 32*(j>>3) :
                    i==7 ? 255-4*j : i<72 ? (j==i-8 ? 255 : 128) : next();
                data[j]=v;
            } else {
                int16_t c=i<5 ? (j ? 0 : (int[]){0,-1024,1016,-256,256}[i]) :
                    i==5 ? (checker ? 16 : -16) : i==6 ? 1 : i==7 ? -1 :
                    i<72 ? (j==i-8 ? 37 : 0) : (int)(next()>>3)-16;
                memcpy(data+2*j,&c,2);
            }
        }
        memcpy(original,data,sizeof data);
        unsigned n=mode ? inverse(data,arg) : forward(data,arg);
        unsigned size=arg ? arg : 8;
        if(n!=(mode ? size*size : 256) || memcmp(data,original,128) ||
           memcmp(data+128+n,original+128+n,sizeof data-128-n)) return 1;
        if(i==(mode ? 0 : 1)) for(unsigned j=0;j<n;j++)
            if(data[128+j]!=(mode ? 128 : 0)) return 2;
        if(fwrite(original,1,sizeof data,stdout)!=sizeof data ||
           fwrite(data,1,sizeof data,stdout)!=sizeof data) return 3;
    }
    return 0;
}
C
"$CLANG" "-DJPEG_ALL_SCALES=$JPEG_ALL_SCALES" -I. -I"$src" -O2 -fuse-ld=mold "${units[@]}" native.c -o native
./native >answers
cat >compare.rs <<'RS'
fn compare(run: impl Fn(&str, &mut [u8], &[u64], u64) -> Result<u64,String>) {
    let answers=std::fs::read("answers").unwrap();
    let mut kernels=vec![
        ("forward",0,256),("inverse",8,64),("forward",1,256),
        ("inverse",0,64),("inverse",4,16),("inverse",2,4),("inverse",1,1),
    ];
    if env!("JPEG_ALL_SCALES")=="1" {
        for size in [3,5,6,7,9,10,11,12,13,14,15,16] {
            kernels.push(("inverse",size,size*size));
        }
    }
    assert_eq!(answers.len(),kernels.len()*96*800);
    for (i,row) in answers.chunks_exact(800).enumerate() {
        let (input,expected)=row.split_at(400);
        let (name,arg,n)=kernels[i/96];
        let mut data=input.to_vec();
        assert_eq!(run(name,&mut data,&[arg],1_000_000),Ok(n),"{name}({arg}) case {}",i%96);
        assert_eq!(data,expected,"{name}({arg}) case {}",i%96);
    }
    println!("libjpeg-turbo: 192 forward and {} inverse blocks matched native C",(kernels.len()-2)*96);
}
RS
run_comparisons
