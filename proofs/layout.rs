#![forbid(unsafe_code)]
use vstd::prelude::*;

verus! {

spec fn limit() -> int { 16777216 }
spec fn natural(a: int) -> bool { a == 1 || a == 2 || a == 4 || a == 8 }
spec fn pad(n: int, a: int) -> int { ((n + a - 1) / a) * a }

proof fn rounding(n: int, a: int)
    requires 0 <= n <= limit(), natural(a),
    ensures
        n <= pad(n, a) < n + a,
        pad(n, a) <= limit(),
        pad(n, a) % a == 0,
{
    if a == 1 {} else if a == 2 {} else if a == 4 {} else {}
}

proof fn least(n: int, a: int, candidate: int)
    requires 0 <= n <= candidate, natural(a), candidate % a == 0,
    ensures pad(n, a) <= candidate,
{
    if a == 1 {
        assert(candidate % 1 == 0);
        assert(candidate == (candidate / 1) * 1);
        assert((n + 0) / 1 <= candidate / 1);
        assert(pad(n, 1) <= candidate);
    }
    if a == 2 {
        assert(candidate % 2 == 0);
        assert(candidate == (candidate / 2) * 2);
        assert((n + 1) / 2 <= candidate / 2);
        assert(pad(n, 2) <= candidate);
    }
    if a == 4 {
        assert(candidate % 4 == 0);
        assert(candidate == (candidate / 4) * 4);
        assert((n + 3) / 4 <= candidate / 4);
        assert(pad(n, 4) <= candidate);
    }
    if a == 8 {
        assert(candidate % 8 == 0);
        assert(candidate == (candidate / 8) * 8);
        assert((n + 7) / 8 <= candidate / 8);
        assert(pad(n, 8) <= candidate);
    }
}

struct Field { size: int, align: int }

spec fn used(fs: Seq<Field>, count: nat) -> int
    decreases count
{
    if count == 0 { 0 } else {
        let i = (count - 1) as nat;
        pad(used(fs, i), fs[i as int].align) + fs[i as int].size
    }
}

spec fn alignment(fs: Seq<Field>, count: nat) -> int
    decreases count
{
    if count == 0 { 1 } else {
        let i = (count - 1) as nat;
        let old = alignment(fs, i);
        let a = fs[i as int].align;
        if old >= a { old } else { a }
    }
}

spec fn offset(fs: Seq<Field>, i: nat) -> int {
    pad(used(fs, i), fs[i as int].align)
}

spec fn accepted(fs: Seq<Field>) -> bool {
    forall|i: nat| i < fs.len() ==> {
        let f = #[trigger] fs[i as int];
        &&& natural(f.align)
        &&& 1 <= f.size <= limit()
        &&& used(fs, i + 1) <= limit()
    }
}

proof fn prefix(fs: Seq<Field>, n: nat)
    requires accepted(fs), n <= fs.len(),
    ensures
        natural(alignment(fs, n)),
        0 <= used(fs, n) <= limit(),
        n > 0 ==> used(fs, n) > 0,
    decreases n
{
    if n > 0 {
        let i = (n - 1) as nat;
        prefix(fs, i);
        let f = fs[i as int];
        assert(natural(f.align));
        rounding(used(fs, i), f.align);
        // Even a field rejected after addition fits in a 32-bit usize.
        assert(offset(fs, i) + f.size <= 33554432);
    }
}

proof fn field(fs: Seq<Field>, i: nat, n: nat)
    requires accepted(fs), i < n <= fs.len(),
    ensures
        fs[i as int].align <= alignment(fs, n),
        offset(fs, i) % fs[i as int].align == 0,
        used(fs, i) <= offset(fs, i),
        offset(fs, i) + fs[i as int].size <= used(fs, n),
    decreases n
{
    let j = (n - 1) as nat;
    prefix(fs, j);
    rounding(used(fs, j), fs[j as int].align);
    if i != j { field(fs, i, j); }
}

spec fn stride(fs: Seq<Field>) -> int {
    pad(used(fs, fs.len()), alignment(fs, fs.len()))
}

proof fn record(fs: Seq<Field>, i: nat)
    requires accepted(fs), i < fs.len(),
    ensures
        1 <= stride(fs) <= limit(),
        stride(fs) % fs[i as int].align == 0,
        0 <= offset(fs, i),
        offset(fs, i) + fs[i as int].size <= stride(fs),
{
    let n = fs.len();
    prefix(fs, i);
    prefix(fs, n);
    field(fs, i, n);
    let a = alignment(fs, n);
    let b = fs[i as int].align;
    rounding(used(fs, n), a);
    assert(natural(b));
    assert(stride(fs) % a == 0);
    let z = stride(fs);
    if a == 8 {
        assert(z % 8 == 0);
        assert(z % 4 == 0 && z % 2 == 0);
    } else if a == 4 {
        assert(z % 4 == 0);
        assert(z % 2 == 0);
    } else if a == 2 { assert(z % 2 == 0); }
    if b == 1 { assert(z % 1 == 0); }
    else if b == 2 { assert(z % 2 == 0); }
    else if b == 4 { assert(z % 4 == 0); }
    else { assert(z % 8 == 0); }
}

proof fn disjoint_fields(fs: Seq<Field>, i: nat, j: nat)
    requires accepted(fs), i < j < fs.len(),
    ensures offset(fs, i) + fs[i as int].size <= offset(fs, j),
{
    field(fs, i, j);
    field(fs, j, fs.len());
}

// Both the current low word and the scaled index are signed. A negative
// intermediate offset can be rebased before the first memory access.
spec fn gep(base: int, scale: int, index: int) -> Option<int> {
    let pos = base + scale * index;
    if i32::MIN <= pos <= i32::MAX { Some(pos) } else { None }
}

proof fn array_field(fs: Seq<Field>, f: nat, count: int, i: int, base: int)
    requires
        accepted(fs), f < fs.len(), 0 <= i < count, 0 <= base,
        base + stride(fs) * count <= limit(),
    ensures ({
        let start = base + stride(fs) * i;
        let pos = start + offset(fs, f);
        &&& gep(base, stride(fs), i) == Some(start)
        &&& gep(start, 1, offset(fs, f)) == Some(pos)
        &&& gep(base, 1, stride(fs) * i + offset(fs, f)) == Some(pos)
        &&& base <= start <= pos
        &&& pos + fs[f as int].size <= base + stride(fs) * count
        &&& pos + fs[f as int].size <= start + stride(fs)
    }),
{
    record(fs, f);
    let s = stride(fs);
    assert(0 <= s * i && s * i + s <= s * count) by(nonlinear_arith)
        requires s >= 1, 0 <= i < count;
}

// Model the zero-extending resize and field append in global_record.
// Each part is the fully decoded payload, excluding enclosing padding.
type Parts = Seq<Seq<u8>>;

spec fn shaped(fs: Seq<Field>, parts: Parts) -> bool {
    accepted(fs) && fs.len() == parts.len()
    && forall|i:int| 0 <= i < fs.len() ==> parts[i].len() == fs[i].size
}

spec fn extend_zero(data: Seq<u8>, end: int) -> Seq<u8> {
    data + Seq::new((end - data.len()) as nat, |_i:int| 0u8)
}

spec fn encoded(fs: Seq<Field>, parts: Parts, n: nat) -> Seq<u8>
    decreases n
{
    if n == 0 { Seq::empty() }
    else {
        let i = (n-1) as nat;
        extend_zero(encoded(fs, parts, i), offset(fs,i)) + parts[i as int]
    }
}

spec fn image(fs: Seq<Field>, parts: Parts) -> Seq<u8> {
    extend_zero(encoded(fs,parts,fs.len()), stride(fs))
}

proof fn resize_byte(data: Seq<u8>, end: int, p: int)
    requires data.len() <= end,
    ensures
        extend_zero(data,end).len() == end,
        0 <= p < data.len() ==> extend_zero(data,end)[p] == data[p],
        data.len() <= p < end ==> extend_zero(data,end)[p] == 0u8,
{
    let zeros = Seq::new((end-data.len()) as nat, |_i:int| 0u8);
    if data.len() <= p < end {
        assert(zeros[p-data.len()] == 0u8);
    }
}

proof fn encoded_size(fs: Seq<Field>, parts: Parts, n: nat)
    requires shaped(fs,parts), n <= fs.len(),
    ensures encoded(fs,parts,n).len() == used(fs,n),
    decreases n
{
    if n > 0 {
        let i = (n-1) as nat;
        encoded_size(fs,parts,i);
        field(fs,i,n);
        resize_byte(encoded(fs,parts,i), offset(fs,i), 0);
        assert(parts[i as int].len() == fs[i as int].size);
    }
}

// Every later append preserves both the payload and the preceding gap.
proof fn retained_byte(fs: Seq<Field>, parts: Parts, n: nat, f: nat, p: int)
    requires shaped(fs,parts), f < n <= fs.len(),
        used(fs,f) <= p < offset(fs,f) + fs[f as int].size,
    ensures
        p < offset(fs,f) ==> encoded(fs,parts,n)[p] == 0u8,
        p >= offset(fs,f) ==> encoded(fs,parts,n)[p] == parts[f as int][p-offset(fs,f)],
    decreases n
{
    let i = (n-1) as nat;
    let prior = encoded(fs,parts,i);
    let start = offset(fs,i);
    prefix(fs,f);
    field(fs,i,n);
    encoded_size(fs,parts,i);
    resize_byte(prior,start,p);
    if f < i {
        retained_byte(fs,parts,i,f,p);
        field(fs,f,i);
        assert(p < prior.len());
    } else {
        assert(i == f);
        assert(parts[f as int].len() == fs[f as int].size);
    }
}

proof fn record_image(fs: Seq<Field>, parts: Parts, f: nat, p: int)
    requires shaped(fs,parts), f < fs.len(),
    ensures
        image(fs,parts).len() == stride(fs),
        used(fs,fs.len()) <= p < stride(fs) ==> image(fs,parts)[p] == 0u8,
        used(fs,f) <= p < offset(fs,f) ==> image(fs,parts)[p] == 0u8,
        offset(fs,f) <= p < offset(fs,f)+fs[f as int].size ==>
            image(fs,parts)[p] == parts[f as int][p-offset(fs,f)],
{
    let n = fs.len();
    prefix(fs,n);
    rounding(used(fs,n),alignment(fs,n));
    encoded_size(fs,parts,n);
    resize_byte(encoded(fs,parts,n),stride(fs),p);
    prefix(fs,f);
    field(fs,f,n);
    if used(fs,f) <= p < offset(fs,f) + fs[f as int].size {
        retained_byte(fs,parts,n,f,p);
    }
}

proof fn fixed_member(fs: Seq<Field>, parts: Parts, f: nat,
                      width: int, count: int, i: int, byte: int)
    requires shaped(fs,parts), f < fs.len(),
        fs[f as int].align == width, fs[f as int].size == count * width,
        0 <= i < count, 0 <= byte < width,
    ensures ({
        let start = offset(fs,f);
        let p = start + width * i + byte;
        &&& 0 <= p < stride(fs)
        &&& gep(start,width,i) == Some(p-byte)
        &&& image(fs,parts)[p] == parts[f as int][width*i+byte]
    }),
{
    let start = offset(fs,f);
    let p = start + width * i + byte;
    assert(0 <= width*i && width*i + byte < count*width) by(nonlinear_arith)
        requires 0 <= i < count, 0 <= byte < width;
    record(fs,f);
    record_image(fs,parts,f,p);
}

proof fn signed_delta(index: int, scale: int, base: int)
    requires
        -9223372036854775808 <= index <= 9223372036854775807,
        0 <= scale <= 16777216, i32::MIN <= base <= i32::MAX,
    ensures
        -154742504910672534362390528 <= scale * index <= 154742504910672534362390528,
        -154742504910672534362390528 + i32::MIN <= scale * index + base
            <= 154742504910672534362390528 + i32::MAX,
        gep(base, scale, index).is_some() == (i32::MIN <= base + scale * index <= i32::MAX),
{
    assert(-154742504910672534362390528 <= scale * index <= 154742504910672534362390528)
        by(nonlinear_arith)
        requires -9223372036854775808 <= index <= 9223372036854775807,
            0 <= scale <= 16777216;
}

proof fn rebase(base: int, delta: int)
    requires
        i32::MIN <= base <= i32::MAX,
        i32::MIN <= base + delta <= i32::MAX,
    ensures
        gep(base, 1, delta) == Some(base + delta),
        gep(base + delta, 1, -delta) == Some(base),
{}

proof fn distinct_bases(a: u64, b: u64, x: u32, y: u32)
    requires a >> 32 != b >> 32,
    ensures
        ((a & 0xffffffff00000000u64) | (x as u64)) !=
        ((b & 0xffffffff00000000u64) | (y as u64)),
{
    assert(((a & 0xffffffff00000000u64) | (x as u64)) !=
        ((b & 0xffffffff00000000u64) | (y as u64))) by(bit_vector)
        requires a >> 32 != b >> 32;
}

// A padded two-field record and the second record of a two-element array.
proof fn layout_witness()
{
    let fs = seq![Field { size: 1, align: 1 }, Field { size: 4, align: 4 }];
    assert(fs.len() == 2);
    assert(fs[0].size == 1 && fs[0].align == 1);
    assert(fs[1].size == 4 && fs[1].align == 4);
    assert(used(fs, 0) == 0);
    assert(used(fs, 1) == 1);
    assert(used(fs, 2) == 8);
    assert(alignment(fs, 0) == 1);
    assert(alignment(fs, 1) == 1);
    assert(alignment(fs, 2) == 4);
    assert(accepted(fs)) by {
        assert forall|i: nat| i < fs.len() implies {
            let f = #[trigger] fs[i as int];
            &&& natural(f.align)
            &&& 1 <= f.size <= limit()
            &&& used(fs, i + 1) <= limit()
        } by {
            if i == 0 { assert(used(fs, i+1) == 1); }
            else { assert(i == 1 && used(fs, i+1) == 8); }
        }
    }
    rounding(used(fs, fs.len()), alignment(fs, fs.len()));
    assert(stride(fs) < 12);
    disjoint_fields(fs, 0, 1);
    array_field(fs, 1, 2, 1, 0);
}

}
fn main() {}
