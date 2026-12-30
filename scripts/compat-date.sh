#!/usr/bin/env bash
# Check Gregorian and ISO week conversions with Howard Hinnant date.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/compare-guest.sh
: "${CLANGXX:=clang++}" "${DATE_OPT:=2}"
case ${1:-} in
    --all) modes=(--interpret --whole --opt);;
    --interpret|--whole|--opt) modes=("$1");;
    *) echo 'Use --all, --interpret, --whole or --opt' >&2; exit 2;;
esac
case $DATE_OPT in 1|2|3|s|z) ;; *) echo 'Invalid DATE_OPT' >&2; exit 2;; esac
if [[ -n ${DATE_ARCHIVE:-} ]]; then DATE_ARCHIVE=$(realpath "$DATE_ARCHIVE"); fi
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
if [[ -n ${DATE_ARCHIVE:-} ]]; then
    cp "$DATE_ARCHIVE" source.tar.gz
else
    curl -fsSL --retry 2 --max-time 60 \
        https://codeload.github.com/HowardHinnant/date/tar.gz/refs/tags/v3.0.3 -o source.tar.gz
fi
echo '30de45a34a2605cca33a993a9ea54e8f140f23b1caf1acf3c2fd436c42c7d942  source.tar.gz' | sha256sum -c --status
tar -xzf source.tar.gz date-3.0.3/include
cat >client.cpp <<'CPP'
#include <date/date.h>
#include <date/iso_week.h>
#include <cstring>

extern "C" int probe(unsigned char* out, int y, unsigned m, unsigned d, int shift) {
    date::year_month_day input{date::year(y),date::month(m),date::day(d)};
    if (!input.ok()) return -2147483647-1;
    auto start=date::sys_days(input);
    auto moved=start+date::days(shift);
    date::year_month_day result{moved};
    iso_week::year_weeknum_weekday week{moved};
    int year=int(result.year()), iso=int(week.year());
    int ordinal=(moved-date::sys_days(result.year()/date::January/1)).count()+1;
    std::memcpy(out,&year,4);
    std::memcpy(out+4,&iso,4);
    std::memcpy(out+8,&ordinal,4);
    out[12]=unsigned(result.month());
    out[13]=unsigned(result.day());
    out[14]=unsigned(week.weeknum());
    out[15]=unsigned(week.weekday());
    out[16]=result.year().is_leap();
    out[17]=date::weekday(moved).c_encoding();
    out[18]=unsigned((result.year()/result.month()/date::last).day());
    out[19]=date::sys_days(week)==moved && date::sys_days(result)==moved;
    return start.time_since_epoch().count();
}
CPP
cat >native.cpp <<'CPP'
#include <cstdio>
#include <cstring>

extern "C" int probe(unsigned char*,int,unsigned,unsigned,int);
int main() {
    static_assert(sizeof(int)==4);
    int args[4];
    while (std::fread(args,1,sizeof(args),stdin)==sizeof(args)) {
        unsigned char out[24];
        std::memset(out,0xa5,sizeof(out));
        int result=probe(out,args[0],args[1],args[2],args[3]);
        if (std::fwrite(&result,1,4,stdout)!=4 ||
            std::fwrite(out,1,sizeof(out),stdout)!=sizeof(out)) return 1;
    }
    return std::ferror(stdin) ? 1 : 0;
}
CPP
cat >cases.py <<'PY'
from calendar import monthrange
from datetime import date, timedelta
from pathlib import Path
from struct import pack
from subprocess import run

cases = []
for year in range(1800, 2200):
    for month in range(1, 13):
        last = monthrange(year, month)[1]
        cases.extend([(year, month, last, 1), (year, month, last + 1, 0)])
    cases.extend((year, 1, 1, offset) for offset in range(-4, 4))
for year in (-32000, -9999, -401, -400, -100, -4, -1, 0, 1, 4, 100, 400, 1582, 9999, 16000, 32000):
    for month, day in ((0, 1), (1, 0), (2, 28), (2, 29), (3, 1), (10, 15), (12, 31), (13, 1)):
        cases.extend((year, month, day, offset) for offset in (-146097, -1, 0, 146097))
assert len(cases) == 13312
inputs = [pack("<4i", *args) for args in cases]
answers = run(["./native"], input=b"".join(inputs), stdout=-1, check=True).stdout
assert len(answers) == 28 * len(cases)
epoch = date(1970, 1, 1)
with Path("rows").open("wb") as rows:
    for i, (year, month, day, offset) in enumerate(cases):
        out = answers[i*28:(i+1)*28]
        if 1800 <= year <= 2199:
            try:
                start = date(year, month, day)
            except ValueError:
                expected = pack("<i", -2**31) + bytes([0xa5])*24
            else:
                moved = start + timedelta(days=offset)
                iso, week, weekday = moved.isocalendar()
                ordinal = (moved - date(moved.year, 1, 1)).days + 1
                expected = pack("<4i8B", (start - epoch).days, moved.year, iso, ordinal,
                                moved.month, moved.day, week, weekday,
                                monthrange(moved.year, 2)[1] == 29, weekday % 7,
                                monthrange(moved.year, moved.month)[1], 1) + bytes([0xa5])*4
            assert out == expected, cases[i]
        rows.write(inputs[i] + out)
PY
cat >compare.rs <<'RS'
fn compare(run: impl Fn(&str, &mut [u8], &[u64], u64) -> Result<u64,String>) {
    let rows=std::fs::read("rows").unwrap();
    assert_eq!(rows.len(),13312*44);
    for (i,row) in rows.chunks_exact(44).enumerate() {
        let field=|n:usize| u64::from(u32::from_le_bytes(row[n*4..n*4+4].try_into().unwrap()));
        let args=[field(0),field(1),field(2),field(3)];
        let mut out=[0xa5;24];
        assert_eq!(run("probe",&mut out,&args,100_000),Ok(field(4)),"case {i}");
        assert_eq!(&out,&row[20..],"case {i}");
        if field(4)==1<<31 {
            assert_eq!(out,[0xa5;24]);
        } else {
            assert_eq!(out[19],1,"round trip {i}");
            assert_eq!(&out[20..],&[0xa5;4]);
        }
    }
    println!("13312 Gregorian and ISO week cases matched native date");
}
RS
flags=(-std=c++17 "-O$DATE_OPT" -Idate-3.0.3/include)
"$CLANGXX" "${flags[@]}" -fuse-ld=mold client.cpp native.cpp -o native
python3 cases.py
"$CLANGXX" "${flags[@]}" -S -emit-llvm client.cpp -o linked.ll
grep -Fq '%"class.date::day" = type { i8 }' linked.ll
grep -Fq '[12 x %"class.date::day"]' linked.ll
run_comparisons
