#!/usr/bin/env bash
# Compare two Itanium virtual tables and devirtualized direct calls.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/compare-guest.sh
: "${CLANGXX:=clang++}"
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
cat >client.cpp <<'CPP'
#ifdef __GXX_RTTI
#include <typeinfo>
#endif
struct Base {
    long x;
    explicit Base(int v):x(v) {}
    virtual int eval(int n) const=0;
    virtual int bump(int n) { return x+=n; }
};
struct Sum final: Base {
    using Base::Base;
    __attribute__((noinline)) int eval(int n) const override { return x+n; }
};
struct Middle: Base {
    using Base::Base;
    int bump(int n) override { return x+=2*n; }
};
struct Product final: Middle {
    using Middle::Middle;
    __attribute__((noinline)) int eval(int n) const override { return x*n; }
    int bump(int n) override { return x-=n; }
};
__attribute__((noinline)) int dispatch(Base& r,int n) {
    int start=r.eval(n);
    int next=r.bump(n);
    int result=start+next+r.eval(2);
#if defined(__GXX_RTTI) && !defined(DYNAMIC_TYPES) && !defined(POINTER_CASTS) && !defined(CAST_TOP)
    if (typeid(r)==typeid(Sum)) result+=301;
    if (typeid(r)!=typeid(Product)) result-=73;
    if (&typeid(r)==&typeid(Product)) result+=907;
#endif
    return result;
}
#ifdef DYNAMIC_TYPES
__attribute__((noinline)) int compare_types(Base& a, Base& b) {
    int value=typeid(a)==typeid(b) ? 41 : 17;
    return value+(&typeid(a)==&typeid(b) ? 300 : 90);
}
#endif
#ifdef POINTER_CASTS
struct Other { virtual int value() const { return 7; } };
__attribute__((noinline)) int cast_result(Base* p, int n) {
    Sum* sum=dynamic_cast<Sum*>(p);
    Product* product=dynamic_cast<Product*>(p);
    Middle* middle=dynamic_cast<Middle*>(p);
    Other* other=dynamic_cast<Other*>(p);
    int value=sum ? sum->eval(n) : 17;
    if (other) value+=199;
    value+=product ? product->eval(n) : 31;
    if (middle) value+=middle->bump(1);
    return value;
}
#endif
#ifdef CAST_TOP
__attribute__((noinline)) void* top(Base* p) {
    return dynamic_cast<void*>(p);
}
#endif
extern "C" int probe(unsigned char* p,int x,int n) {
    Sum a(x);
    Product b(x);
    Base& r=p[0]?static_cast<Base&>(a):static_cast<Base&>(b);
    int y=dispatch(r,n);
#ifdef CAST_TOP
    void* full=top(x ? &r : nullptr);
    y+=!full ? -91 : full==&a ? 13 : full==&b ? 29 : 101;
#endif
#ifdef POINTER_CASTS
    y+=cast_result(x ? &r : nullptr,n);
#endif
#ifdef DYNAMIC_TYPES
    // The second reference can have the same type without aliasing r.
    Sum c(n);
    y+=compare_types(r,c);
#endif
    p[1]=static_cast<unsigned char>(a.x);
    p[2]=static_cast<unsigned char>(b.x);
    return y+a.eval(n)-b.eval(n);
}
CPP
cat >native.cpp <<'CPP'
#include <cstdio>
extern "C" int probe(unsigned char*, int, int);
int main() {
    for (int i=0;i<2;i++) for (int x=-8;x<=8;x++) for (int n=-4;n<=4;n++) {
        unsigned char p[4]={static_cast<unsigned char>(i),0,0,199};
        int result=probe(p,x,n);
        std::printf("%d %d %d %d %d %d\n",i,x,n,result,p[1],p[2]);
    }
}
CPP
cat >compare.rs <<'RS'
fn compare(run: impl Fn(&str, &mut [u8], &[u64], u64) -> Result<u64,String>) {
    let rows=include_str!("answers");
    assert_eq!(rows.lines().count(),306);
    let word=|x:i32| u64::from(x as u32);
    for row in rows.lines() {
        let fields:Vec<_>=row.split_whitespace().map(|s|s.parse::<i32>().unwrap()).collect();
        let [choice,x,n,expected,a,b]:[i32;6]=fields.try_into().unwrap();
        let mut p=[choice as u8,0,0,199];
        assert_eq!(run("probe",&mut p,&[word(x),word(n)],100_000),Ok(word(expected)),"{row}");
        assert_eq!(p,[choice as u8,a as u8,b as u8,199],"{row}");
    }
    println!("306 direct and virtual dispatch cases matched native C++");
}
RS
for rtti in -fno-rtti -frtti dynamic casts top casts0 top0 dynamic0; do
    echo "Testing $rtti"
    mkdir "case$rtti"
    cd "case$rtti"
    cp ../compare.rs .
    flags=(-std=c++17 -O2)
    if [[ $rtti == dynamic ]]; then
        flags+=(-frtti -DDYNAMIC_TYPES)
    elif [[ $rtti == casts ]]; then
        flags+=(-frtti -DPOINTER_CASTS)
    elif [[ $rtti == top ]]; then
        flags+=(-frtti -DCAST_TOP)
    elif [[ $rtti == dynamic0 ]]; then
        flags=(-std=c++17 -O0 -frtti -DDYNAMIC_TYPES)
    elif [[ $rtti == casts0 ]]; then
        flags=(-std=c++17 -O0 -frtti -DPOINTER_CASTS)
    elif [[ $rtti == top0 ]]; then
        flags=(-std=c++17 -O0 -frtti -DCAST_TOP)
    else
        flags+=("$rtti")
    fi
    "$CLANGXX" "${flags[@]}" -fuse-ld=mold ../client.cpp ../native.cpp -o native
    ./native >answers
    "$CLANGXX" "${flags[@]}" -S -emit-llvm ../client.cpp -o linked.ll
    # Keep the dispatch and direct call sites live in the input being tested.
    grep -Eq 'call .*i32 %[0-9]+\(' linked.ll
    grep -q 'call .*@_ZNK3Sum4evalEi(' linked.ll
    grep -q 'call .*@_ZNK7Product4evalEi(' linked.ll
    grep -q '^@_ZTV3Sum =' linked.ll
    grep -q '^@_ZTV7Product =' linked.ll
    if [[ $rtti == casts0 || $rtti == top0 ]]; then
        grep -q 'ptr @__cxa_pure_virtual,' linked.ll
        grep -q 'ptr @_ZTV4Base, i32 0, i32 0, i32 2)' linked.ll
    fi
    if [[ $rtti == -frtti ]]; then
        grep -Eq 'icmp (eq|ne) ptr .*@_ZTS3Sum' linked.ll
        grep -q 'call i32 @strcmp(' linked.ll
        grep -Eq 'icmp (eq|ne) ptr .*@_ZTI7Product' linked.ll
        grep -q '^@_ZTI3Sum =' linked.ll
        grep -q '^@_ZTI7Product = .*ptr @_ZTI6Middle }' linked.ll
        grep -q '^@_ZTI6Middle = .*ptr @_ZTI4Base }' linked.ll
    elif [[ $rtti == dynamic || $rtti == dynamic0 ]]; then
        if [[ $rtti == dynamic0 ]]; then
            grep -Eq 'getelementptr inbounds ptr, ptr %[0-9]+, i64 -1' linked.ll
            grep -Fq '%"class.std::type_info" = type' linked.ll
        fi
        grep -q 'call i32 @strcmp(' linked.ll
        grep -Eq 'icmp (eq|ne) ptr %[0-9]+, %[0-9]+' linked.ll
        if grep -Eq '^ +%.*@_ZT[IS]' linked.ll; then exit 1; fi
    elif [[ $rtti == casts ]]; then
        grep -Eq 'icmp (eq|ne) ptr %[0-9]+, getelementptr inbounds inrange.*@_ZTV3Sum' linked.ll
        grep -Eq 'icmp (eq|ne) ptr %[0-9]+, getelementptr inbounds inrange.*@_ZTV7Product' linked.ll
        grep -Eq 'call ptr @__dynamic_cast.*@_ZTI4Base, .*@_ZTI6Middle, i64 0' linked.ll
        grep -Eq 'call ptr @__dynamic_cast.*@_ZTI4Base, .*@_ZTI5Other, i64 -2' linked.ll
    elif [[ $rtti == casts0 ]]; then
        grep -Eq 'call ptr @__dynamic_cast.*@_ZTI4Base, .*@_ZTI3Sum, i64 0' linked.ll
        grep -Eq 'call ptr @__dynamic_cast.*@_ZTI4Base, .*@_ZTI5Other, i64 -2' linked.ll
    elif [[ $rtti == top0 ]]; then
        grep -Eq 'getelementptr inbounds i64, ptr %[0-9]+, i64 -2' linked.ll
        if grep -Eq '^ +%.*@_ZT[IS]|@__dynamic_cast' linked.ll; then exit 1; fi
    elif [[ $rtti == top ]]; then
        grep -Eq 'getelementptr .*i64 -16' linked.ll
        if grep -Eq '^ +%.*@_ZT[IS]|@__dynamic_cast' linked.ll; then exit 1; fi
    fi
    run_comparisons
    cd ..
done
