#!/usr/bin/env bash
# Compare tl::expected value/error callbacks and two typed unwinds.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/compare-guest.sh
: "${CLANGXX:=clang++}"
if [[ -n ${EXPECTED_ARCHIVE:-} ]]; then EXPECTED_ARCHIVE=$(realpath "$EXPECTED_ARCHIVE"); fi
case ${1:-} in
    --all) modes=(--interpret --whole --opt);;
    --interpret|--whole|--opt) modes=("$1");;
    *) echo 'Use --all, --interpret, --whole or --opt' >&2; exit 2;;
esac
cargo build --offline --locked --quiet --bin remelt --lib
remelt=$(realpath "${CARGO_TARGET_DIR:-target}/debug/remelt")
library=$(realpath "${CARGO_TARGET_DIR:-target}/debug/libremelt.rlib")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
if [[ -n ${EXPECTED_ARCHIVE:-} ]]; then
    cp "$EXPECTED_ARCHIVE" expected.tgz
else
    curl -fsSL --retry 2 --max-time 120 https://codeload.github.com/TartanLlama/expected/tar.gz/refs/tags/v1.1.0 -o expected.tgz
fi
echo '1db357f46dd2b24447156aaf970c4c40a793ef12a8a9c2ad9e096d9801368df6  expected.tgz' | sha256sum -c --status
tar -xzf expected.tgz expected-1.1.0/include/tl/expected.hpp
cat >client.cpp <<'CPP'
#include <tl/expected.hpp>
using Result=tl::expected<int,int>;

__attribute__((noinline)) static int checked(int x) {
    if (x%7==0) tl::detail::throw_exception(x+91);
    return x*3+1;
}
__attribute__((noinline)) static int recover(int error) {
    if (error%5==0) tl::detail::throw_exception(static_cast<unsigned>(error+17));
    return 256-error;
}
extern "C" unsigned probe(unsigned char *trace, int x) {
    Result in=x<0 ? Result(tl::make_unexpected(-x)) : Result(x);
    try {
        auto result=in.map([&](int v) {
            trace[0]=1;
            return checked(v);
        }).and_then([&](int v) -> Result {
            trace[1]=1;
            if (v%4==0) return tl::make_unexpected(v/4);
            return v;
        }).map_error([&](int e) {
            trace[2]=1;
            return e+2;
        }).or_else([&](int e) -> Result {
            trace[3]=1;
            if (e%3==0) return tl::make_unexpected(e);
            return recover(e);
        });
        trace[4]=result.has_value() ? 1 : 2;
        return result.value_or(2001);
    } catch (int e) {
        trace[4]=3;
        return 3000+e;
    } catch (unsigned e) {
        trace[4]=4;
        return 4000+e;
    }
}
CPP
cat >native.cpp <<'CPP'
#include <cstdio>
extern "C" unsigned probe(unsigned char *, int);
int main() {
    for(int i=-128;i<=127;i++) {
        unsigned char trace[8]={0,0,0,0,0,17,31,63};
        auto result=probe(trace,i);
        std::printf("%u",result);
        for(auto byte:trace) std::printf(" %u",static_cast<unsigned>(byte));
        std::puts("");
    }
}
CPP
flags=(-std=c++17 -fexceptions -DNDEBUG -O2 -Iexpected-1.1.0/include)
"$CLANGXX" "${flags[@]}" -fuse-ld=mold client.cpp native.cpp -o native
./native >answers
"$CLANGXX" "${flags[@]}" -S -emit-llvm client.cpp -o linked.ll
# Do not silently pass after a change that removes real exception edges.
grep -q 'invoke ' linked.ll
grep -q 'landingpad ' linked.ll
grep -q 'call void @__cxa_throw(' linked.ll
cat >compare.rs <<'RS'
fn compare(run: impl Fn(&str, &mut [u8], &[u64], u64) -> Result<u64,String>) {
    let rows=include_str!("answers");
    assert_eq!(rows.lines().count(),256);
    let mut counts=[0;4];
    for (x,row) in (-128i32..=127).zip(rows.lines()) {
        let mut fields=row.split_whitespace();
        let result=fields.next().unwrap().parse::<u64>().unwrap();
        let expected:Vec<_>=fields.map(|s|s.parse::<u8>().unwrap()).collect();
        let mut trace=[0,0,0,0,0,17,31,63];
        assert_eq!(run("probe",&mut trace,&[x as u32 as u64],100_000),Ok(result),"x={x}");
        assert_eq!(trace.as_slice(),expected,"x={x}");
        counts[usize::from(trace[4])-1]+=1;
    }
    println!("tl::expected values, errors, int and unsigned catches matched C++: {counts:?}");
    assert_eq!(counts,[148,71,19,18]);
}
RS
run_comparisons
