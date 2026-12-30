#!/usr/bin/env bash
# Compare libpng in-memory reads with both native C and the original sample bytes.
set -euo pipefail
cd "$(dirname "$0")/.."
case ${LIBPNG_PROFILE:-default} in
    default) config=;;
    small) config="-DPNG_NO_READ_ANCILLARY_CHUNKS -DPNG_NO_PROGRESSIVE_READ -DPNG_NO_READ_QUANTIZE";;
    *) echo 'Invalid LIBPNG_PROFILE' >&2; exit 2;;
esac
source scripts/libpng-source.sh
png=$PWD/libpng-1.6.55
zlib=$PWD/zlib-1.3.1
# Generate the official read-only configuration out of tree.
make -s -f "$png/scripts/pnglibconf.mak" srcdir="$png" CC="$CLANG" \
    CPPFLAGS="-I$png -I$zlib $config -DPNG_NO_STDIO -DPNG_NO_SETJMP -DPNG_NO_FLOATING_ARITHMETIC -DPNG_NO_FLOATING_POINT -DPNG_NO_WRITE -DPNG_NO_READ_TRANSFORMS" pnglibconf.h
cat > read.c <<'C'
#include <png.h>
#include <string.h>
struct source { const unsigned char *p; size_t left; unsigned rows; unsigned extra; int interlaced; };
static void readfn(png_structp reader, png_bytep out, size_t n) {
    struct source *src = png_get_io_ptr(reader);
    if (src->left < n) png_error(reader, "truncated");
    memcpy(out, src->p, n);
    src->p += n;
    src->left -= n;
}
static void rowfn(png_structp reader, png_uint_32 row, int pass) {
    struct source *src = png_get_io_ptr(reader);
    if (src->interlaced || (pass == 0 && row == src->rows + 1)) src->rows++;
}
static int chunkfn(png_structp reader, png_unknown_chunkp chunk) {
    struct source *src = png_get_user_chunk_ptr(reader);
    if (memcmp(chunk->name, "ruSt", 4) || chunk->size != 2 ||
        memcmp(chunk->data, "ok", 2)) return -1;
    src->extra++;
    return 1;
}
unsigned read_image(unsigned char *data, size_t n) {
    struct source src = { data, n, 0, 0, 0 };
    png_structp reader = png_create_read_struct(PNG_LIBPNG_VER_STRING, NULL, NULL, NULL);
    if (!reader) return 0;
    png_infop info = png_create_info_struct(reader);
    unsigned result = 0;
    if (info) {
        png_set_read_fn(reader, &src, readfn);
        png_set_read_status_fn(reader, rowfn);
        png_set_read_user_chunk_fn(reader, &src, chunkfn);
        png_read_info(reader, info);
        size_t bytes = png_get_rowbytes(reader, info);
        unsigned height = png_get_image_height(reader, info);
        unsigned width = png_get_image_width(reader, info);
        if (bytes <= 1024 && height <= 128) {
            result = bytes * height;
            memset(data+n, 0, result);
            int passes = png_set_interlace_handling(reader);
            src.interlaced = passes == 7;
            unsigned expected = 0;
            for (int p = 0; p < passes; ++p) {
                if (passes == 1) expected = height;
                else if (PNG_PASS_COLS(width, p)) expected += PNG_PASS_ROWS(height, p);
                for (unsigned y = 0; y < height; ++y)
                    png_read_row(reader, data+n+bytes*y, NULL);
            }
            png_read_end(reader, NULL);
            if (src.rows != expected || src.extra != 1) result = 0;
        }
    }
    png_destroy_read_struct(&reader, &info, NULL);
    return result;
}
C
objects=()
for source in read.c "$png"/png{,error,get,mem,pread,read,rio,rutil,set,trans}.c \
              "$zlib"/{adler32,crc32,inflate,inffast,inftrees,zutil}.c; do
    object=$(basename "$source" .c).bc
    extra=()
    case $object in
        pngerror.bc) extra=(-DPNG_ABORT=__builtin_trap);;
        pngrutil.bc) extra=(-fno-vectorize);;
    esac
    "$CLANG" -O2 -DNDEBUG -I. -I"$png" -I"$zlib" "${extra[@]}" -emit-llvm -c "$source" -o "$object"
    objects+=("$object")
done
"$LLVM_LINK" "${objects[@]}" -o all.bc
"$OPT" -passes=internalize,globaldce --internalize-public-api-list=read_image -S all.bc -o linked.ll
"$remelt" check linked.ll
python3 - <<'PYTHON'
from pathlib import Path
from struct import pack
from zlib import compress, crc32

def chunk(kind, data):
    return pack(">I", len(data)) + kind + data + pack(">I", crc32(kind + data))

def filter_row(f, row, prev, bpp):
    out = bytearray([f])
    for i, x in enumerate(row):
        a = row[i-bpp] if i >= bpp else 0
        b = prev[i]
        c = prev[i-bpp] if i >= bpp else 0
        p = a + b - c
        paeth = min((a,b,c), key=lambda x: abs(x-p))
        out.append((x - (0, a, b, (a+b)//2, paeth)[f]) & 255)
    return out

def pack_pixels(values, bits):
    if bits >= 8:
        return bytes(values)
    data = bytearray((len(values) * bits + 7) // 8)
    for i, value in enumerate(values):
        data[i * bits // 8] |= value << (8 - bits - i * bits % 8)
    return data

adam7 = [(0,0,8,8), (4,0,8,8), (0,4,4,8), (2,0,4,4),
         (0,2,2,4), (1,0,2,2), (0,1,1,2)]
for color, channels in [(0,1),(2,3),(3,1),(4,2),(6,4)]:
    depths = {0:[1,2,4,8,16], 3:[1,2,4,8]}.get(color, [8,16])
    for bits in depths:
        sizes = [(1,1), (7,5), (17,8)] if bits >= 8 else [(8,1), (16,5), (24,8)]
        for width, height in sizes:
            bpp = max(1, channels * bits // 8)
            mask = (1 << min(8, bits)) - 1
            pixels = [bytes((x*39 + y*71 + x*y*3 + 251) & mask
                            for x in range(width*bpp)) for y in range(height)]
            samples = b"".join(pack_pixels(row, bits) for row in pixels)
            palette = b""
            if color == 3:
                rgb = bytes(i & 255 for i in range(3 * (1 << bits)))
                palette = chunk(b"PLTE", rgb)
            for interlace, passes in enumerate([[(0,0,1,1)], adam7]):
                data = bytearray()
                for x0, y0, dx, dy in passes:
                    if x0 >= width:
                        continue
                    prev = bytes(width*bpp)
                    for y in range(y0, height, dy):
                        r = pixels[y]
                        values = b"".join(r[x*bpp:(x+1)*bpp] for x in range(x0, width, dx))
                        row = pack_pixels(values, bits)
                        data.extend(filter_row(y%5, row, prev, bpp))
                        prev = row
                ihdr = pack(">IIBBBBB", width, height, bits, color, 0, 0, interlace)
                encoded = compress(data)
                mid = len(encoded)//2
                png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + palette
                       + chunk(b"ruSt", b"ok") + chunk(b"IDAT", encoded[:mid])
                       + chunk(b"IDAT", encoded[mid:]) + chunk(b"IEND", b""))
                name = f"image-{interlace}-{color}-{bits}-{width}"
                Path(name+".png").write_bytes(png)
                Path(name+".raw").write_bytes(samples)
PYTHON
cat > oracle.c <<'C'
#include <stdio.h>
unsigned read_image(unsigned char *, size_t);
int main(int argc, char **argv) {
    unsigned char data[65536 + 1024 * 128];
    for (int i = 1; i < argc; ++i) {
        FILE *f = fopen(argv[i], "rb");
        if (!f) return 1;
        size_t n = fread(data, 1, 65536, f);
        if (ferror(f) || !feof(f) || fclose(f)) return 2;
        unsigned size = read_image(data, n);
        if (!size || size > 1024 * 128) return 3;
        printf("%s ", argv[i]);
        for (size_t k = 0; k < size; ++k) printf("%02x", (unsigned)data[n+k]);
        putchar('\n');
    }
    return ferror(stdout);
}
C
"$CLANG" -O2 -fuse-ld=mold -ffunction-sections -fdata-sections -Wl,--gc-sections oracle.c all.bc -o oracle
./oracle image-*.png > answers
cat > compare.rs <<'RS'
fn compare<E: std::fmt::Debug>(run: impl Fn(&str, &mut [u8], &[u64], u64) -> Result<u64, E>) {
    let answers = std::fs::read_to_string("answers").unwrap();
    assert_eq!(answers.lines().count(), 90);
    for row in answers.lines() {
        let (path, hex) = row.split_once(' ').unwrap();
        let png = std::fs::read(path).unwrap();
        let raw = std::fs::read(std::path::Path::new(path).with_extension("raw")).unwrap();
        let n = png.len();
        assert_eq!(raw.len() * 2, hex.len());
        for (i, &x) in raw.iter().enumerate() {
            assert_eq!(x, u8::from_str_radix(&hex[2*i..2*i+2], 16).unwrap());
        }
        let mut data = png.clone();
        data.resize(n + raw.len() + 8, 0xa5);
        let mut expected = data.clone();
        expected[n..n + raw.len()].copy_from_slice(&raw);
        let result = run("read_image", &mut data, &[n as u64], 10_000_000);
        assert_eq!(result.unwrap(), raw.len() as u64, "{path}");
        assert_eq!(data, expected, "{path}");
    }
    println!("libpng matched 90 sequential and Adam7 PNG images and original sample bytes");
}
RS
run_comparisons
