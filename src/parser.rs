//! Line-oriented frontend for Clang's textual, opaque-pointer IR.
use crate::*;
#[path = "aggregate.rs"]
mod aggregate;
#[path = "atomic.rs"]
mod atomic;
#[path = "pair.rs"]
mod pair;
#[path = "vector.rs"]
mod vector;
use std::collections::{BTreeMap, BTreeSet};
include!("abi_signatures.rs");
include!("byte_fields.rs");
include!("relative.rs");

const BLOCK_LIMIT: usize = 4096;
const FUNCTION_LINES: usize = 65_536;
const MODULE_LINES: usize = 131_072;

type Parsed<T> = Result<T, String>;

#[derive(Clone, Copy)]
struct Cursor<'a>(&'a str);

impl<'a> Cursor<'a> {
    fn next(&mut self) -> Parsed<&'a str> {
        self.scan().ok_or_else(|| "unexpected end of line".into())
    }

    // Failed lookahead at end of line is common and needs no diagnostic.
    fn scan(&mut self) -> Option<&'a str> {
        let s = self.0.trim_start();
        if s.is_empty() {
            return None;
        }
        let len = match s.find(|ch: char| ch.is_whitespace() || ",()[]=:{}".contains(ch)) {
            Some(0) => 1,
            Some(n) => n,
            None => s.len(),
        };
        self.0 = &s[len..];
        Some(&s[..len])
    }
    fn peek(mut self) -> Option<&'a str> {
        self.scan()
    }
    fn take(&mut self, token: &str) -> bool {
        let mut lookahead = *self;
        if lookahead.scan() == Some(token) {
            *self = lookahead;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, token: &str) -> Parsed<()> {
        if self.take(token) {
            Ok(())
        } else {
            Err(format!("expected '{token}'"))
        }
    }
    fn name(&mut self, prefix: char) -> Parsed<&'a str> {
        let s = self
            .next()?
            .strip_prefix(prefix)
            .ok_or_else(|| format!("expected {prefix} identifier"))?;
        if !valid_name(s) {
            return Err("unsupported identifier".into());
        }
        Ok(s)
    }
    fn end(self) -> Parsed<()> {
        if self.0.trim().is_empty() {
            Ok(())
        } else {
            Err("unexpected trailing tokens".into())
        }
    }
}

impl<'a> Cursor<'a> {
    // Clang quotes qualified C++ record names because a colon normally
    // terminates a token. Keep this syntax local to type positions.
    fn record_name(&mut self) -> Parsed<&'a str> {
        let Some(rest) = self.0.trim_start().strip_prefix("%\"") else {
            return self.name('%');
        };
        let (name, tail) = rest.split_once('"').ok_or("unterminated record name")?;
        let path = name
            .strip_prefix("class.")
            .or_else(|| name.strip_prefix("struct."))
            .ok_or("unsupported qualified record")?;
        if name.len() > 256
            || !path.contains("::")
            || !path.split("::").all(|part| {
                part.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                    && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            })
        {
            return Err("unsupported qualified record".into());
        }
        self.0 = tail;
        Ok(name)
    }
}

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-.$_".contains(&b))
}

impl Cursor<'_> {
    fn attributes(&mut self) -> Parsed<()> {
        loop {
            match self.peek() {
                Some(
                    "noundef" | "signext" | "zeroext" | "nonnull" | "noalias" | "readonly"
                    | "readnone" | "writeonly" | "nocapture" | "returned" | "inreg" | "immarg"
                    | "allocptr" | "dead_on_unwind" | "writable" | "nofpclass_none",
                ) => {
                    self.next()?;
                }
                Some("align") => {
                    self.next()?;
                    self.alignment()?;
                }
                Some(
                    "dereferenceable"
                    | "dereferenceable_or_null"
                    | "captures"
                    | "range"
                    | "initializes",
                ) => {
                    self.next()?;
                    self.expect("(")?;
                    let mut depth = 1;
                    while depth > 0 {
                        match self.next()? {
                            "(" => depth += 1,
                            ")" => depth -= 1,
                            _ => {}
                        }
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn alignment(&mut self) -> Parsed<()> {
        if self
            .next()?
            .parse::<u64>()
            .is_ok_and(|n| n.is_power_of_two() && n <= 1 << 32)
        {
            Ok(())
        } else {
            Err("invalid alignment".into())
        }
    }

    fn memory_suffix(&mut self) -> Parsed<()> {
        if self.take(",") {
            self.expect("align")?;
            self.alignment()?;
        }
        Ok(())
    }
}

// Internally keep pointers distinct from i64, even on a 64-bit target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ty {
    Void,
    Ptr,
    Addr1,
    Byte(u32),
    Int(u32),
    Float(u32),
}

fn address_pair(from: Ty, to: Ty) -> bool {
    matches!((from, to), (Ty::Ptr, Ty::Addr1) | (Ty::Addr1, Ty::Ptr))
}

impl Ty {
    fn bits(self) -> u32 {
        match self {
            Self::Void => 0,
            Self::Ptr | Self::Addr1 => 64,
            Self::Int(w) | Self::Float(w) | Self::Byte(w) => w,
        }
    }
    fn bytes(self) -> Parsed<usize> {
        match self {
            Self::Int(1 | 8 | 16 | 32 | 64) | Self::Float(_) | Self::Ptr | Self::Addr1 => {
                Ok(self.bits().div_ceil(8) as usize)
            }
            _ => Err("unsupported memory layout".into()),
        }
    }
    // A non-atomic i24 access touches three bytes. Its allocation
    // stride can include padding, so do not use this for layout or GEP.
    fn access_bytes(self) -> Parsed<usize> {
        match self {
            Self::Int(24) => Ok(3),
            _ => self.bytes(),
        }
    }

    fn float_width(self) -> Parsed<u32> {
        match self {
            Self::Float(w) => Ok(w),
            _ => Err("expected float or double".into()),
        }
    }
    fn integer(self) -> Parsed<u32> {
        match self {
            Self::Int(w) => Ok(w),
            _ => Err("expected integer".into()),
        }
    }
}

#[derive(Clone)]
struct Storage {
    packed: bool,
    size: usize,
    element: Option<(usize, Option<String>)>,
    align: usize,
    depth: u8,
    fields: Vec<(usize, Member)>,
}

#[derive(Clone, PartialEq, Eq)]
enum Member {
    Scalar(Ty),
    PackedMask,
    Array(usize),
    Fixed(usize, usize, Ty),
    RecordArray(String),
    Named(String),
}

// Extracted verbatim by the address proof.
fn gep_array_span(count: usize, stride: usize) -> Result<usize, &'static str> {
    let size = count.checked_mul(stride).ok_or("array too large")?;
    if size > 16 * 1024 * 1024 {
        return Err("array too large");
    }
    Ok(size)
}

impl Storage {
    fn empty_record() -> Self {
        Self {
            packed: false,
            size: 0,
            align: 1,
            depth: 1,
            element: None,
            fields: Vec::new(),
        }
    }

    fn push_field(&mut self, size: usize, align: usize, kind: Member) -> Parsed<()> {
        if self.fields.len() >= 256 {
            return Err("too many struct fields".into());
        }
        // Both operands are bounded by 16 MiB. A field's alignment is at most 128.
        let offset = self.size.next_multiple_of(align);
        self.size = offset + size;
        if self.size > 16 * 1024 * 1024 {
            return Err("struct too large".into());
        }
        self.align = self.align.max(align);
        self.fields.push((offset, kind));
        Ok(())
    }

    fn finish(mut self) -> Self {
        self.size = self.size.next_multiple_of(self.align);
        self
    }
}

// Keep named references as keys. A shared record used by many parents must
// never expand to a separate copy of its entire transitive layout each time.
struct Records<'a> {
    pending: BTreeMap<&'a str, (usize, Cursor<'a>)>,
    resolved: BTreeMap<&'a str, Storage>,
    layout: StructLayout,
    explicit_layout: bool,
}

impl<'a> Records<'a> {
    fn resolve(&mut self, name: &'a str, depth: u8) -> Parsed<()> {
        if depth > 16 {
            return Err("named struct nesting limit".into());
        }
        if self.resolved.contains_key(name) {
            return Ok(());
        }
        let (line, mut c) = self
            .pending
            .remove(name)
            .ok_or("unknown or cyclic named field")?;
        let storage = self
            .fields(&mut c, depth)
            .map_err(|e| format!("line {line}: named struct: {e}"))?;
        self.resolved.insert(name, storage);
        Ok(())
    }

    fn fields(&mut self, c: &mut Cursor<'a>, depth: u8) -> Parsed<Storage> {
        // An explicitly packed outer record does not change the
        // stride or internal padding of any of its field types.
        let packed = self.explicit_layout && c.take("<");
        let field_align = |natural| if packed { 1 } else { natural };
        if !self.layout.natural || !c.take("{") {
            return Err("expected supported struct layout".into());
        }
        let mut record = Storage::empty_record();
        record.packed = packed;
        loop {
            if c.0.trim_start().starts_with('%') {
                let name = c.record_name()?;
                self.resolve(name, depth + 1)?;
                let nested = &self.resolved[name];
                record.depth = record.depth.max(nested.depth + 1);
                if record.depth > 16 {
                    return Err("named struct nesting limit".into());
                }
                record.push_field(
                    nested.size,
                    field_align(nested.align),
                    Member::Named(name.to_owned()),
                )?;
            } else if c.take("[") {
                let count = c
                    .next()?
                    .parse::<usize>()
                    .map_err(|_| "invalid array field length")?;
                c.expect("x")?;
                let (elem, align, kind) = if c.0.trim_start().starts_with('%') {
                    let name = c.record_name()?;
                    self.resolve(name, depth + 1)?;
                    let nested = &self.resolved[name];
                    record.depth = record.depth.max(nested.depth + 1);
                    if record.depth > 16 {
                        return Err("named struct nesting limit".into());
                    }
                    (nested.size, nested.align, Member::RecordArray(name.into()))
                } else {
                    let (ty, elem) = c.scalar_field(self.layout)?;
                    (elem, elem, Member::Fixed(elem, count, ty))
                };
                c.expect("]")?;
                let size = count
                    .checked_mul(elem)
                    .filter(|&n| n > 0 && n <= 16 * 1024 * 1024)
                    .ok_or("array field size outside permitted range")?;
                record.push_field(size, field_align(align), kind)?;
            } else if c.0.trim_start().starts_with('<') {
                let (size, stride) = c.vector_storage(self.layout)?;
                record.push_field(
                    size,
                    field_align(size),
                    stride.map_or(Member::PackedMask, Member::Array),
                )?;
            } else {
                let (ty, bytes) = c.scalar_field(self.layout)?;
                record.push_field(bytes, field_align(bytes), Member::Scalar(ty))?;
            }
            if c.take("}") {
                break;
            }
            c.expect(",")?;
        }
        if packed {
            c.expect(">")?;
        }
        c.end()?;
        Ok(record.finish())
    }
}

// Only natural scalar layouts are admitted. Compute these permissions once
// per module rather than rescanning the layout string for every instruction.
#[derive(Clone, Copy)]
struct StructLayout {
    natural: bool,
    i64_natural: bool,
    default_vectors: bool,
}

// AS1 is an ordinary flat data address on this target. Reject custom
// representations, special pointer flags, non-integral spaces and alternate
// stack/program/global defaults, even when pointer sizes happen to agree.
fn flat_address_layout(layout: &str) -> bool {
    let mut seen = [false; 2];
    for field in layout.split('-') {
        let key = field.split(':').next().unwrap_or_default();
        if key == "ni" || key.starts_with(['A', 'P', 'G']) && !matches!(key, "A0" | "P0" | "G0") {
            return false;
        }
        if let Some(number) = key.strip_prefix('p') {
            let space = match number {
                "" | "0" => 0,
                "1" => 1,
                _ if number.parse::<u32>().is_ok_and(|n| n > 1) => continue,
                _ => return false,
            };
            if seen[space]
                || !matches!(
                    field.split_once(':').map(|p| p.1),
                    Some("64:64" | "64:64:64" | "64:64:64:64")
                )
            {
                return false;
            }
            seen[space] = true;
        }
    }
    true
}

impl StructLayout {
    fn from_layout(layout: &str) -> Self {
        let mut natural = true;
        let mut i64_natural = false;
        for field in layout.split('-') {
            let mut parts = field.split(':');
            let key = parts.next().unwrap_or_default();
            let first = parts.next().unwrap_or_default();
            natural &= match key {
                "a" => matches!(first, "0" | "8"),
                "p" | "p0" => {
                    first == "64"
                        && parts.next() == Some("64")
                        && parts.nth(1).is_none_or(|index| index == "64")
                }
                "i1" | "i8" => first == "8",
                "i16" => first == "16",
                "i32" | "f32" => first == "32",
                "i64" => {
                    i64_natural = first == "64";
                    i64_natural
                }
                "f64" => first == "64",
                _ if key.starts_with('A') => key == "A0",
                _ => true,
            }
        }
        Self {
            natural,
            i64_natural,
            default_vectors: !layout.split('-').any(|field| field.starts_with('v')),
        }
    }
}

impl Cursor<'_> {
    fn scalar_field(&mut self, layout: StructLayout) -> Parsed<(Ty, usize)> {
        let ty = self.ty()?;
        if ty == Ty::Int(64) && !layout.i64_natural {
            return Err("struct requires explicit i64:64 alignment in data layout".into());
        }
        Ok((ty, ty.bytes()?))
    }
    fn ty(&mut self) -> Parsed<Ty> {
        let t = self.next()?;
        match t {
            "ptr" if self.take("addrspace") => {
                self.expect("(")?;
                let space = match self.next()? {
                    "0" => Ty::Ptr,
                    "1" => Ty::Addr1,
                    _ => return Err("unsupported pointer address space".into()),
                };
                self.expect(")")?;
                Ok(space)
            }
            "ptr" => Ok(Ty::Ptr),
            "float" => Ok(Ty::Float(32)),
            "double" => Ok(Ty::Float(64)),
            _ => match t.strip_prefix('i').and_then(|s| s.parse::<u32>().ok()) {
                Some(w @ 1..=64) => Ok(Ty::Int(w)),
                _ => Err("expected ptr, i1 through i64, float or double".into()),
            },
        }
    }

    fn resolve_storage<'s>(
        &mut self,
        layout: StructLayout,
        types: &'s BTreeMap<&str, Storage>,
    ) -> Parsed<std::borrow::Cow<'s, Storage>> {
        use std::borrow::Cow;
        if self.0.trim_start().starts_with('%') {
            let name = self.record_name()?;
            return types
                .get(name)
                .map(Cow::Borrowed)
                .ok_or_else(|| "unknown named struct".into());
        }
        self.storage(layout, types).map(Cow::Owned)
    }

    fn storage(
        &mut self,
        layout: StructLayout,
        types: &BTreeMap<&str, Storage>,
    ) -> Parsed<Storage> {
        if self.0.trim_start().starts_with('<') {
            let (size, stride) = self.vector_storage(layout)?;
            return Ok(Storage {
                size,
                align: size,
                element: stride.map(|n| (n, None)),
                ..Storage::empty_record()
            });
        }
        if self.take("{") {
            if !layout.natural {
                return Err("unsupported struct data layout".into());
            }
            let mut record = Storage::empty_record();
            loop {
                if self.take("[") {
                    let count = self
                        .next()?
                        .parse::<usize>()
                        .map_err(|_| "invalid array field length")?;
                    self.expect("x")?;
                    let (ty, bytes) = self.scalar_field(layout)?;
                    self.expect("]")?;
                    let size = gep_array_span(count, bytes)?;
                    if size == 0 {
                        return Err("empty array field".into());
                    }
                    record.push_field(size, bytes, Member::Fixed(bytes, count, ty))?;
                } else {
                    let (ty, bytes) = self.scalar_field(layout)?;
                    record.push_field(bytes, bytes, Member::Scalar(ty))?;
                }
                if self.take("}") {
                    break;
                }
                self.expect(",")?;
            }
            return Ok(record.finish());
        }
        if self.take("[") {
            let count = self
                .next()?
                .parse::<usize>()
                .map_err(|_| "invalid array length")?;
            self.expect("x")?;
            let (elem, name) = if self.0.trim_start().starts_with('%') {
                if count == 0 {
                    return Err("empty array of records".into());
                }
                let name = self.record_name()?;
                (
                    types.get(name).ok_or("unknown array record")?.size,
                    Some(name.to_owned()),
                )
            } else {
                (self.ty()?.bytes()?, None)
            };
            self.expect("]")?;
            let size = count
                .checked_mul(elem)
                .filter(|n| *n <= 16 * 1024 * 1024)
                .ok_or("array too large")?;
            Ok(Storage {
                size,
                element: Some((elem, name)),
                ..Storage::empty_record()
            })
        } else {
            Ok(Storage {
                size: self.ty()?.bytes()?,
                element: None,
                ..Storage::empty_record()
            })
        }
    }

    fn ret_ty(&mut self) -> Parsed<Ty> {
        if self.take("void") {
            Ok(Ty::Void)
        } else {
            self.ty()
        }
    }
}

include!("record_abi.rs");

struct Signature<'a> {
    // Plain integer formals of internal functions with no SSA references.
    unused: std::collections::BTreeSet<&'a str>,
    pair: Option<[Ty; 2]>,
    passing: Vec<Option<RecordPassing<'a>>>,
    variadic: bool,
    fast: bool,
    name: &'a str,
    args: Vec<(&'a str, Ty)>,
    ret: Ty,
}

fn header(line: &str) -> Parsed<Signature<'_>> {
    let mut c = Cursor(line);
    c.expect("define")?;
    let mut fast = false;
    let mut local = false;
    while matches!(
        c.peek(),
        Some(
            "dso_local"
                | "dso_preemptable"
                | "private"
                | "internal"
                | "external"
                | "hidden"
                | "protected"
                | "ccc"
                | "fastcc"
                | "linkonce_odr"
                | "weak_odr"
                | "available_externally"
                | "weak"
                | "linkonce"
        )
    ) {
        let modifier = c.next()?;
        fast |= modifier == "fastcc";
        local |= matches!(modifier, "internal" | "private");
    }
    c.attributes()?;
    let pair = if c.take("{") {
        let a = c.ty()?;
        c.expect(",")?;
        let b = c.ty()?;
        c.expect("}")?;
        Some([a, b])
    } else {
        None
    };
    let ret = if pair.is_some() {
        Ty::Void
    } else {
        c.ret_ty()?
    };
    let name = c.name('@')?;
    c.expect("(")?;
    let mut args = Vec::new();
    let mut passing = Vec::new();
    let mut unused = std::collections::BTreeSet::new();
    let mut variadic = false;
    if !c.take(")") {
        loop {
            if args.len() >= 256 {
                return Err("too many arguments".into());
            }
            if c.take("...") {
                variadic = true;
                c.expect(")")?;
                break;
            }
            let ty = c.ty()?;
            let plain = local && matches!(ty, Ty::Int(_)) && c.0.trim_start().starts_with('%');
            passing.push(c.record_passing(ty)?);
            let arg = c.name('%')?;
            if plain {
                unused.insert(arg);
            }
            args.push((arg, ty));
            if c.take(")") {
                break;
            }
            c.expect(",")?;
        }
    }
    if !c.0.trim_end().ends_with('{') || c.0.contains('}') {
        return Err("expected opening brace on definition line".into());
    }
    if pair.is_some() {
        if variadic
            || args.len() >= 256
            || passing
                .iter()
                .any(|a| matches!(a, Some(RecordPassing::ReturnSlot(_))))
        {
            return Err("unsupported pair return convention".into());
        }
        // The empty name cannot collide with an LLVM argument or label.
        args.insert(0, ("", Ty::Ptr));
        passing.insert(0, None);
    }
    Ok(Signature {
        unused,
        pair,
        passing,
        variadic,
        name,
        args,
        ret,
        fast,
    })
}

include!("libc.rs");
#[path = "intrinsics.rs"]
mod intrinsics;
#[path = "variadic.rs"]
mod variadic;

type Source<'a> = (usize, &'a str);
struct Body<'a> {
    sig: Signature<'a>,
    labels: BTreeMap<String, usize>,
    registers: BTreeMap<&'a str, usize>,
    blocks: Vec<Vec<Source<'a>>>,
}

impl Signature<'_> {
    fn discard_poison(&self, index: usize, c: &mut Cursor<'_>) -> bool {
        self.args
            .get(index)
            .is_some_and(|(name, _)| self.unused.contains(name))
            && c.take("poison")
    }
}

fn collect<'a>(mut sig: Signature<'a>, lines: &[Source<'a>]) -> Parsed<Body<'a>> {
    // Any mention disqualifies the parameter, even in unreachable blocks.
    // Check raw names before SSA lowering can remove a use.
    for &(_, text) in lines {
        if sig.unused.is_empty() {
            break;
        }
        for token in text.split('%').skip(1) {
            let name = token
                .split(|c: char| !c.is_ascii_alphanumeric() && !"-.$_".contains(c))
                .next()
                .unwrap_or_default();
            sig.unused.remove(name);
        }
    }
    let mut labels = BTreeMap::new();
    let mut registers = BTreeMap::new();
    let mut implicit = 0;
    for &(name, _) in &sig.args {
        if registers.insert(name, registers.len()).is_some() {
            return Err("duplicate argument".into());
        }
        if name.parse::<usize>().is_ok() {
            implicit += 1;
        }
    }
    if sig.variadic {
        // The empty key cannot appear in LLVM text. Preserve implicit label numbering.
        registers.insert("", registers.len());
    }
    let mut blocks: Vec<Vec<Source<'a>>> = Vec::new();
    for &(n, s) in lines {
        if let Some(label) = s.strip_suffix(':') {
            if !valid_name(label)
                || labels.insert(label.to_string(), blocks.len()).is_some()
                || blocks.len() >= BLOCK_LIMIT
            {
                return Err(format!("line {n}: invalid, duplicate or excessive blocks"));
            }
            blocks.push(Vec::new());
            continue;
        }
        if blocks.is_empty() {
            labels.insert(implicit.to_string(), 0);
            blocks.push(Vec::new());
        }
        if s.starts_with('%') {
            let name = Cursor(s).name('%')?;
            if registers.len() >= 16384 || registers.insert(name, registers.len()).is_some() {
                return Err(format!("line {n}: duplicate or excessive registers"));
            }
        }
        if let Some(block) = blocks.last_mut() {
            block.push((n, s));
        }
    }
    if blocks.is_empty() || blocks.iter().any(Vec::is_empty) {
        return Err("missing basic block contents".into());
    }
    if registers.keys().any(|&name| labels.contains_key(name)) {
        return Err("label collides with value".into());
    }
    Ok(Body {
        sig,
        labels,
        registers,
        blocks,
    })
}

// LLVM's hexadecimal float syntax encodes a widened binary64 value. Preserve
// the sign and payload explicitly when narrowing a NaN to avoid quieting it.
fn float_constant(text: &str, width: u32) -> Parsed<Val> {
    let value = if let Some(hex) = text.strip_prefix("0x") {
        if hex.len() != 16 {
            return Err("expected 16 hexadecimal digits".into());
        }
        f64::from_bits(u64::from_str_radix(hex, 16).map_err(|_| "invalid floating literal")?)
    } else {
        let v = text
            .parse::<f64>()
            .map_err(|_| "expected floating literal")?;
        if !v.is_finite() || !text.contains('.') {
            return Err("unsupported floating literal".into());
        }
        v
    };
    let bits = value.to_bits();
    if width == 64 {
        return Ok(Val::Imm(bits));
    }
    if value.is_nan() {
        if bits & ((1u64 << 29) - 1) != 0 {
            return Err("NaN payload cannot fit float".into());
        }
        let sign = (bits >> 32) & 0x8000_0000;
        return Ok(Val::Imm(sign | 0x7f80_0000 | ((bits >> 29) & 0x007f_ffff)));
    }
    let narrow = value as f32;
    if f64::from(narrow).to_bits() != bits {
        return Err("inexact float literal".into());
    }
    Ok(Val::Imm(u64::from(narrow.to_bits())))
}

fn int_literal(s: &str, w: u32) -> Parsed<u64> {
    if s == "false" && w == 1 {
        return Ok(0);
    }
    if s == "true" && w == 1 {
        return Ok(1);
    }
    let v = s
        .parse::<i128>()
        .map_err(|_| "invalid integer or unsupported constant")?;
    if v < -(1i128 << (w - 1)) || v >= 1i128 << w {
        return Err("constant outside integer range".into());
    }
    Ok(v as u64 & (u64::MAX >> (64 - w)))
}

// A quoted LLVM byte string uses two hex digits per escape, or a doubled
// backslash. Commas, semicolons and metadata-looking text inside it are data.
fn byte_string(c: &mut Cursor<'_>, out: &mut Vec<u8>, expected: usize) -> Parsed<()> {
    let raw =
        c.0.trim_start()
            .strip_prefix("c\"")
            .ok_or("expected byte string")?;
    let (text, tail) = raw.split_once('"').ok_or("unterminated byte string")?;
    let mut chars = text.bytes();
    while let Some(b) = chars.next() {
        if out.len() == expected {
            return Err("byte string too long".into());
        }
        if b != b'\\' {
            out.push(b);
            continue;
        }
        let first = chars.next().ok_or("incomplete byte escape")?;
        if first == b'\\' {
            out.push(first);
            continue;
        }
        let second = chars.next().ok_or("incomplete byte escape")?;
        let hex = |n: u8| char::from(n).to_digit(16).ok_or("invalid byte escape");
        out.push(((hex(first)? << 4) | hex(second)?) as u8);
    }
    if out.len() != expected {
        return Err("byte string too short".into());
    }
    c.0 = tail;
    Ok(())
}

// Block labels occupy a disjoint range of virtual IDs. The parser allows
// at most 1024 functions and 4096 blocks in each function.
fn block_token(function: usize, block: usize) -> u64 {
    (0xa000_0000u64 | ((function as u64) << 12) | block as u64) << 32
}

type CodeIndex<'a, 'b> = BTreeMap<&'a str, (usize, &'b BTreeMap<String, usize>)>;

fn block_address(c: &mut Cursor<'_>, code: &CodeIndex<'_, '_>) -> Parsed<u64> {
    c.expect("blockaddress")?;
    c.expect("(")?;
    let (function, labels) = code
        .get(c.name('@')?)
        .ok_or("unknown blockaddress function")?;
    c.expect(",")?;
    let block = *labels
        .get(c.name('%')?)
        .ok_or("unknown blockaddress label")?;
    if block == 0 {
        return Err("entry block has no address".into());
    }
    c.expect(")")?;
    Ok(block_token(*function, block))
}

struct GlobalInit<'a, 'b> {
    layout: StructLayout,
    types: &'b BTreeMap<&'a str, Storage>,
    code: &'b CodeIndex<'a, 'b>,
    symbols: &'b BTreeMap<&'a str, usize>,
}

impl GlobalInit<'_, '_> {
    fn pointer(&self, c: &mut Cursor<'_>) -> Parsed<u64> {
        if c.take("null") {
            return Ok(0);
        }
        if c.peek() == Some("blockaddress") {
            return block_address(c, self.code);
        }
        let name = c.name('@')?;
        if let Some(id) = self.symbols.get(name) {
            return Ok((0x8000_0000u64 + *id as u64) << 32);
        }
        let (id, _) = self.code.get(name).ok_or("unknown pointer initializer")?;
        Ok(crate::function_token(*id))
    }
}

// Keep each extent for structural checks. Equal byte counts do not imply
// equal row types. Match the existing sixteen-dimensional GEP bound.
fn scalar_row(c: &mut Cursor<'_>) -> Parsed<(Vec<usize>, Ty)> {
    let mut dims = Vec::new();
    loop {
        c.expect("[")?;
        if dims.len() == 15 {
            return Err("global array nesting limit".into());
        }
        let n = c
            .next()?
            .parse::<usize>()
            .map_err(|_| "invalid row length")?;
        if n == 0 {
            return Err("expected nonempty scalar row".into());
        }
        dims.push(n);
        c.expect("x")?;
        if c.peek() != Some("[") {
            break;
        }
    }
    let ty = c.ty()?;
    if !matches!(ty, Ty::Int(8 | 16 | 32 | 64) | Ty::Float(32 | 64) | Ty::Ptr) {
        return Err("expected nonempty scalar row".into());
    }
    for _ in &dims {
        c.expect("]")?;
    }
    Ok((dims, ty))
}

fn constant_array(c: &mut Cursor<'_>, budget: usize, env: &GlobalInit<'_, '_>) -> Parsed<Vec<u8>> {
    if !c.take("[") {
        return Err("expected array initializer".into());
    }
    let count = c
        .next()?
        .parse::<usize>()
        .map_err(|_| "invalid constant array length")?;
    c.expect("x")?;
    if c.0.trim_start().starts_with('%') || c.peek() == Some("{") {
        return global_record_array(c, count, budget, env);
    }
    if c.peek() == Some("[") {
        let row = scalar_row(c)?;
        c.expect("]")?;
        let size = row
            .0
            .iter()
            .try_fold(row.1.bytes()?, |size, n| size.checked_mul(*n))
            .and_then(|n| n.checked_mul(count))
            .filter(|&n| n <= budget)
            .ok_or("global byte budget exceeded")?;
        if c.take("zeroinitializer") {
            return Ok(vec![0; size]);
        }
        let mut data = Vec::with_capacity(size);
        c.expect("[")?;
        for i in 0..count {
            if i > 0 {
                c.expect(",")?;
            }
            let mut probe = *c;
            if scalar_row(&mut probe)? != row {
                return Err("global row shape mismatch".into());
            }
            data.extend(constant_array(c, size - data.len(), env)?);
        }
        c.expect("]")?;
        return Ok(data);
    }
    let ty = c.ty()?;
    if !matches!(ty, Ty::Int(8 | 16 | 32 | 64) | Ty::Float(32 | 64) | Ty::Ptr) {
        return Err("unsupported constant element width".into());
    }
    let width = ty.bits();
    let bytes = ty.bytes()?;
    let size = count
        .checked_mul(bytes)
        .filter(|n| *n <= budget)
        .ok_or("global byte budget exceeded")?;
    c.expect("]")?;
    let mut data = Vec::with_capacity(size);
    if c.take("zeroinitializer") {
        data.resize(size, 0);
    } else if width == 8 && c.0.trim_start().starts_with("c\"") {
        byte_string(c, &mut data, size)?;
    } else {
        c.expect("[")?;
        for i in 0..count {
            if i > 0 {
                c.expect(",")?;
            }
            if c.ty()? != ty {
                return Err("global element type mismatch".into());
            }
            let bits = match ty {
                Ty::Ptr => env.pointer(c)?,
                Ty::Float(_) => {
                    let Val::Imm(bits) = float_constant(c.next()?, width)? else {
                        return Err("expected floating constant".into());
                    };
                    bits
                }
                _ => int_literal(c.next()?, width)?,
            };
            data.extend_from_slice(&bits.to_le_bytes()[..bytes]);
        }
        c.expect("]")?;
    }
    Ok(data)
}

fn global_header<'a>(
    line: &'a str,
    guest: &mut std::collections::BTreeSet<&str>,
) -> Parsed<(&'a str, Cursor<'a>, bool)> {
    let mut c = Cursor(line);
    let name = c.name('@')?;
    c.expect("=")?;
    let local = c.take("private") || c.take("internal");
    let owned = guest.remove(name);
    if owned && local {
        return Err("guest global must have external linkage".into());
    }
    if owned {
        c.take("dso_local");
    } else if !local {
        // In a linked module there is only one definition. Keep ODR
        // constants read-only and require local symbol resolution.
        c.take("linkonce_odr");
        c.expect("dso_local")?;
    }
    if !c.take("unnamed_addr") {
        c.take("local_unnamed_addr");
    }
    let writable = (local || owned) && c.take("global");
    if owned && !writable {
        return Err("expected a writable definition for guest global".into());
    }
    if !writable {
        c.expect("constant")?;
    }
    Ok((name, c, writable))
}

fn constant_global(
    mut c: Cursor<'_>,
    budget: usize,
    env: &GlobalInit<'_, '_>,
    mutable: bool,
) -> Parsed<Vec<u8>> {
    let types = env.types;
    let data = if c.take("ptr") {
        if budget < 8 {
            return Err("global byte budget exceeded".into());
        }
        let address = if c.take("zeroinitializer") {
            0
        } else {
            env.pointer(&mut c)?
        };
        address.to_le_bytes().to_vec()
    } else if c.take("<") {
        // Clang splits a byte table into packed runs of bytes and zero fills.
        // All fields have alignment one, so the natural offsets are exact.
        let record = c.storage(env.layout, types)?;
        c.expect(">")?;
        if record.fields.is_empty()
            || !record
                .fields
                .iter()
                .all(|(_, f)| matches!(f, Member::Fixed(1, _, Ty::Int(8))))
        {
            return Err("expected packed byte arrays".into());
        }
        if c.take("zeroinitializer") {
            if record.size > budget {
                return Err("global byte budget exceeded".into());
            }
            vec![0; record.size]
        } else {
            c.expect("<")?;
            let data = global_record(&mut c, &record, budget, env)?;
            c.expect(">")?;
            data
        }
    } else if c.peek() == Some("{") {
        let record = c.storage(env.layout, types)?;
        global_record(&mut c, &record, budget, env)?
    } else if c.0.trim_start().starts_with('%') {
        let record = types
            .get(c.record_name()?)
            .ok_or("unknown global record type")?;
        global_record(&mut c, record, budget, env)?
    } else if c.peek() == Some("[") {
        constant_array(&mut c, budget, env)?
    } else {
        let ty = c.ty()?;
        if !matches!(ty, Ty::Int(8 | 16 | 32 | 64) | Ty::Float(32 | 64)) {
            return Err("unsupported global width".into());
        }
        let n = ty.bytes()?;
        if n > budget {
            return Err("global byte budget exceeded".into());
        }
        let bits = if c.take("zeroinitializer") {
            0
        } else if matches!(ty, Ty::Float(_)) {
            let Val::Imm(bits) = float_constant(c.next()?, ty.bits())? else {
                return Err("expected floating constant".into());
            };
            bits
        } else {
            int_literal(c.next()?, ty.bits())?
        };
        bits.to_le_bytes()[..n].to_vec()
    };
    let mut aligned = false;
    let mut grouped = false;
    while c.take(",") {
        if c.take("align") {
            if aligned {
                return Err("duplicate global alignment".into());
            }
            aligned = true;
            c.alignment()?;
        } else if c.take("comdat") {
            if grouped || mutable {
                return Err("unsupported global comdat".into());
            }
            grouped = true;
        } else {
            c.name('!')?;
            c.name('!')?
                .parse::<u32>()
                .map_err(|_| "expected numbered metadata reference")?;
        }
    }
    c.end()?;
    Ok(data)
}

fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    for (i, b) in line.bytes().enumerate() {
        match b {
            b'"' => quoted = !quoted,
            b';' if !quoted => return &line[..i],
            _ => (),
        }
    }
    line
}

struct Use {
    reg: usize,
    edge_to: Option<usize>,
    ty: Ty,
    block: usize,
    pos: usize,
    line: usize,
}

// Clang lowers a closed string interval disjointness test to two
// comparisons and a select. If allocation tags differ, exactly one
// interval precedes the other, independent of the chosen tag order.
// Keep the original number of instructions, including both GEP checks.
fn string_intervals(blocks: &mut [Vec<Inst>], uses: &[Use], regs: usize, strlen: usize) {
    let mut lengths = BTreeMap::new();
    for inst in blocks.iter().flatten() {
        if let Inst::Call(Some(d), id, args) = inst
            && *id == strlen
            && let [base] = args.as_slice()
        {
            lengths.insert(*d, *base);
        }
    }
    if lengths.len() < 2 {
        return;
    }
    let mut reads = vec![0usize; regs];
    for u in uses {
        reads[u.reg] += 1;
    }
    for block in blocks {
        for i in 4..block.len() {
            let [
                Inst::Gep(ea, a, 1, 64, Val::Reg(n)),
                Inst::Cmp(x, px, 64, Val::Reg(left), b2),
                Inst::Gep(eb, b, 1, 64, Val::Reg(m)),
                Inst::Cmp(y, py, 64, Val::Reg(right), a2),
                Inst::Select(_, Val::Reg(cond), Val::Imm(1), Val::Reg(other)),
            ] = &mut block[i - 4..=i]
            else {
                continue;
            };
            if px == "pult"
                && py == "pult"
                && ea == left
                && eb == right
                && a == a2
                && b == b2
                && lengths.get(n) == Some(&*a)
                && lengths.get(m) == Some(&*b)
                && x == cond
                && y == other
                && reads[*x] == 1
                && reads[*y] == 1
            {
                *px = "ult".into();
                *py = "ult".into();
            }
        }
    }
}

struct Decoder<'a, 'b> {
    pair_slot: Option<usize>,
    byval: BTreeMap<usize, usize>,
    records: BTreeMap<usize, aggregate::Record>,
    vectors: BTreeMap<usize, vector::Vector>,
    wide: BTreeMap<usize, vector::Wide>,
    vector_phis: BTreeMap<usize, vector::PhiLane>,
    lowered_prefix: Vec<Inst>,
    expansion_budget: &'b mut usize,
    field_base: Option<Inst>,
    lp64: bool,
    sysv: bool,
    va_frame: Option<(usize, usize)>,
    code: &'b CodeIndex<'a, 'b>,
    globals: &'b BTreeMap<&'a str, usize>,
    relative: &'b RelativeTables<'a>,
    constants: &'b [Vec<u8>],
    number_declarations: &'b std::collections::BTreeSet<&'a str>,
    types: &'b BTreeMap<&'a str, Storage>,
    layout: StructLayout,
    body: &'b Body<'a>,
    signatures: &'b BTreeMap<&'a str, (usize, &'b Signature<'a>)>,
    defs: Vec<Option<(Ty, usize, usize)>>,
    uses: Vec<Use>,
    block: usize,
    pos: usize,
    line: usize,
}

impl Decoder<'_, '_> {
    fn temp_reg(&mut self) -> Parsed<usize> {
        let id = self.defs.len();
        if id >= 16384 {
            return Err("lowering exceeds register budget".into());
        }
        self.defs.push(None);
        Ok(id)
    }

    fn reg(&self, c: &mut Cursor<'_>) -> Parsed<usize> {
        self.body
            .registers
            .get(c.name('%')?)
            .copied()
            .ok_or_else(|| "unknown register".into())
    }

    fn label(&self, c: &mut Cursor<'_>) -> Parsed<usize> {
        self.body
            .labels
            .get(c.name('%')?)
            .copied()
            .ok_or_else(|| "unknown label".into())
    }

    // Clang 19 emits a byte address point for virtual tables. Accept only
    // a range covering exactly the referenced immutable allocation. This
    // keeps all later accesses subject to the existing guest bounds checks.
    fn address_point(&self, c: &mut Cursor<'_>) -> Parsed<u64> {
        c.expect("(")?;
        let start = c
            .next()?
            .parse::<i64>()
            .map_err(|_| "invalid inrange start")?;
        c.expect(",")?;
        let end = c
            .next()?
            .parse::<i64>()
            .map_err(|_| "invalid inrange end")?;
        c.expect(")")?;
        c.expect("(")?;
        c.expect("i8")?;
        c.expect(",")?;
        c.expect("ptr")?;
        let name = c.name('@')?;
        let id = *self.globals.get(name).ok_or("unknown inrange base")?;
        let data = self
            .constants
            .get(id)
            .ok_or("expected constant inrange base")?;
        c.expect(",")?;
        c.expect("i64")?;
        let offset = c
            .next()?
            .parse::<i64>()
            .map_err(|_| "invalid inrange offset")?;
        c.expect(")")?;
        if offset < 0
            || end <= 0
            || start != -offset
            || offset.checked_add(end) != Some(data.len() as i64)
        {
            return Err("inrange must cover the entire constant".into());
        }
        crate::runtime::gep((0x8000_0000u64 + id as u64) << 32, 1, 64, offset as u64)
            .map_err(str::to_owned)
    }

    // A constant projection also works on PHI edges. Resolve from the
    // innermost global outward, without recursion or extra SSA instructions.
    fn constant_gep(&self, c: &mut Cursor<'_>) -> Parsed<u64> {
        let mut path = Vec::new();
        loop {
            if path.len() == 16 {
                return Err("constant GEP nesting limit".into());
            }
            if c.take("inbounds") {
                if path.is_empty() && c.take("inrange") {
                    return self.address_point(c);
                }
            } else {
                c.take("nusw");
            }
            c.take("nuw");
            c.expect("(")?;
            path.push(c.resolve_storage(self.layout, self.types)?);
            c.expect(",")?;
            c.expect("ptr")?;
            if !c.take("getelementptr") {
                break;
            }
        }
        let name = c.name('@')?;
        let id = *self.globals.get(name).ok_or("unknown constant GEP base")?;
        let mut p = (0x8000_0000u64 + id as u64) << 32;
        for storage in path.iter().rev() {
            c.expect(",")?;
            let width = c.ty()?.integer()?;
            p = crate::runtime::gep(p, storage.size, width, int_literal(c.next()?, width)?)?;
            if c.take(",") {
                let width = c.ty()?.integer()?;
                let index = int_literal(c.next()?, width)?;
                if let Some((stride, _)) = storage.element {
                    p = crate::runtime::gep(p, stride, width, index)?;
                } else {
                    if width != 32 {
                        return Err("constant record index must be i32".into());
                    }
                    let (offset, _) = storage
                        .fields
                        .get(index as usize)
                        .ok_or("constant GEP field")?;
                    p = crate::runtime::gep(p, 1, 64, *offset as u64)?;
                }
            }
            c.expect(")")?;
        }
        Ok(p)
    }

    fn value(&mut self, c: &mut Cursor<'_>, ty: Ty) -> Parsed<Val> {
        if c.0.trim_start().starts_with('%') {
            let reg = self.reg(c)?;
            self.uses.push(Use {
                reg,
                edge_to: None,
                ty,
                block: self.block,
                pos: self.pos,
                line: self.line,
            });
            return Ok(Val::Reg(self.byval.get(&reg).copied().unwrap_or(reg)));
        }
        // Clang folds addresses used in pointer assertions into integer
        // constants. Only accept a global or its checked constant GEP.
        if ty == Ty::Int(64) && c.take("ptrtoint") {
            c.expect("(")?;
            c.expect("ptr")?;
            let p = if c.take("getelementptr") {
                self.constant_gep(c)?
            } else {
                let name = c.name('@')?;
                let id = *self.globals.get(name).ok_or("unknown pointer constant")?;
                (0x8000_0000u64 + id as u64) << 32
            };
            c.expect("to")?;
            c.expect("i64")?;
            c.expect(")")?;
            return Ok(Val::Imm(p));
        }
        if ty == Ty::Ptr && c.take("inttoptr") {
            c.expect("(")?;
            c.expect("i64")?;
            let offset = int_literal(c.next()?, 64)?;
            // Only the reserved null allocation ID is available as a
            // numeric constant. No guest object or code token can be named.
            if offset > u64::from(u32::MAX) {
                return Err("constant pointer is not a null-base offset".into());
            }
            c.expect("to")?;
            c.expect("ptr")?;
            c.expect(")")?;
            return Ok(Val::Imm(offset));
        }
        if ty == Ty::Ptr && c.take("getelementptr") {
            return self.constant_gep(c).map(Val::Imm);
        }
        if ty == Ty::Ptr && c.peek() == Some("blockaddress") {
            return block_address(c, self.code).map(Val::Imm);
        }
        if ty == Ty::Ptr && c.0.trim_start().starts_with('@') {
            let name = c.name('@')?;
            if let Some(&(id, _)) = self.signatures.get(name) {
                return Ok(Val::Imm(crate::function_token(id)));
            }
            let id = *self.globals.get(name).ok_or("unknown global")?;
            return Ok(Val::Imm((0x8000_0000u64 + id as u64) << 32));
        }
        let s = c.next()?;
        match (ty, s) {
            (Ty::Ptr, "\x01tolower" | "\x01ctype_b") => {
                let &slot = self.globals.get(s).ok_or("missing ctype table")?;
                Ok(Val::Imm((0x8000_0000u64 + slot as u64) << 32))
            }
            (Ty::Ptr | Ty::Addr1, "null") => Ok(Val::Imm(0)),
            (Ty::Float(width), _) => float_constant(s, width),
            (Ty::Int(w), _) => int_literal(s, w).map(Val::Imm),
            _ => Err("unsupported constant".into()),
        }
    }

    fn merge_operand(&mut self, c: &mut Cursor<'_>, ty: Ty) -> Parsed<Val> {
        if c.take("poison") {
            Ok(Val::Poison)
        } else if c.take("undef") {
            // Choose the all-zero bit pattern independently for this operand.
            Ok(Val::Imm(0))
        } else {
            self.value(c, ty)
        }
    }

    fn typed(&mut self, c: &mut Cursor<'_>) -> Parsed<(Ty, Val)> {
        let t = c.ty()?;
        Ok((t, self.value(c, t)?))
    }

    fn memory_pointer(&mut self, c: &mut Cursor<'_>) -> Parsed<(Ty, Val)> {
        let ty = c.ty()?;
        if !matches!(ty, Ty::Ptr | Ty::Addr1) {
            return Err("expected ptr".into());
        }
        Ok((ty, self.value(c, ty)?))
    }

    fn pointer(&mut self, c: &mut Cursor<'_>) -> Parsed<Val> {
        c.expect("ptr")?;
        self.value(c, Ty::Ptr)
    }

    fn define(&mut self, dst: Option<usize>, ty: Ty) -> Parsed<usize> {
        let d = dst.ok_or("missing result register")?;
        self.defs[d] = Some((ty, self.block, self.pos));
        Ok(d)
    }

    fn float_intrinsic(
        &mut self,
        mut c: Cursor<'_>,
        dst: Option<usize>,
        ret: Ty,
        kind: &str,
        suffix: &str,
    ) -> Parsed<Inst> {
        let width = ret.float_width()?;
        if !matches!((width, suffix), (32, "f32") | (64, "f64")) {
            return Err("invalid floating intrinsic precision".into());
        }
        c.expect("(")?;
        let mut operand = |c: &mut Cursor<'_>| {
            if c.ty()? != ret {
                return Err("floating intrinsic argument type mismatch".into());
            }
            c.attributes()?;
            self.merge_operand(c, ret)
        };
        let x = operand(&mut c)?;
        let source = if kind == "copysign" {
            c.expect(",")?;
            Some(operand(&mut c)?)
        } else {
            None
        };
        c.expect(")")?;
        if c.0.trim_start().starts_with('#') {
            c.next()?;
        }
        c.end()?;

        // Keep the original bits, including signaling NaNs, outside host FP arithmetic.
        let result = self.define(dst, ret)?;
        if !matches!(kind, "fabs" | "copysign") {
            return Ok(Inst::Unary(result, kind.into(), width, x));
        }
        self.float_sign(result, width, x, source)
    }

    fn float_sign(
        &mut self,
        result: usize,
        width: u32,
        x: Val,
        source: Option<Val>,
    ) -> Parsed<Inst> {
        let sign = 1u64 << (width - 1);
        let mask = Val::Imm(sign - 1);
        let Some(y) = source else {
            return Ok(Inst::Bin(result, "and".into(), width, x, mask));
        };
        let magnitude = self.temp_reg()?;
        let polarity = self.temp_reg()?;
        self.lowered_prefix
            .push(Inst::Bin(magnitude, "and".into(), width, x, mask));
        self.lowered_prefix
            .push(Inst::Bin(polarity, "and".into(), width, y, Val::Imm(sign)));
        Ok(Inst::Bin(
            result,
            "or".into(),
            width,
            Val::Reg(magnitude),
            Val::Reg(polarity),
        ))
    }

    fn unary_call(
        &mut self,
        c: &mut Cursor<'_>,
        dst: Option<usize>,
        op: &str,
        ret: Ty,
    ) -> Parsed<Inst> {
        let w = ret.integer()?;
        if op == "bswap" && !matches!(w, 16 | 32 | 48 | 64) {
            return Err("invalid byte swap width".into());
        }
        c.expect("(")?;
        if c.ty()? != ret {
            return Err("unary argument type mismatch".into());
        }
        c.attributes()?;
        let v = self.value(c, ret)?;
        if matches!(op, "abs" | "ctlz" | "cttz") {
            c.expect(",")?;
            c.expect("i1")?;
            c.attributes()?;
            // A true flag permits poison for one exceptional input. Choose the
            // concrete result of the false variant under our defined-input contract.
            if !matches!(self.value(c, Ty::Int(1))?, Val::Imm(_)) {
                return Err("expected constant poison flag".into());
            }
        }
        c.expect(")")?;
        if c.0.trim_start().starts_with('#') {
            c.next()?;
        }
        c.end()?;
        Ok(Inst::Unary(self.define(dst, ret)?, op.into(), w, v))
    }

    fn project(
        &mut self,
        c: &mut Cursor<'_>,
        record: &Storage,
        base: &mut Val,
    ) -> Parsed<(usize, Ty, Val)> {
        let mut record = record;
        let mut offset = 0usize;
        loop {
            let (Ty::Int(32), Val::Imm(field)) = self.typed(c)? else {
                return Err("expected constant i32 struct field".into());
            };
            let (delta, kind) = record
                .fields
                .get(field as usize)
                .ok_or("invalid struct field")?;
            offset += delta;
            if !c.take(",") {
                return Ok((1, Ty::Int(64), Val::Imm(offset as u64)));
            }
            match kind {
                Member::Scalar(_) | Member::PackedMask => {
                    return Err("scalar field cannot be indexed".into());
                }
                Member::Named(name) => {
                    record = self.types.get(name.as_str()).ok_or("unknown field type")?
                }
                Member::RecordArray(name) => {
                    record = self
                        .types
                        .get(name.as_str())
                        .ok_or("unknown array record")?;
                    let (ty, index) = self.typed(c)?;
                    let width = ty.integer()?;
                    if offset != 0 {
                        let tmp = self.temp_reg()?;
                        self.lowered_prefix.push(Inst::Gep(
                            tmp,
                            *base,
                            1,
                            64,
                            Val::Imm(offset as u64),
                        ));
                        *base = Val::Reg(tmp);
                        offset = 0;
                    }
                    if !c.take(",") {
                        return Ok((record.size, ty, index));
                    }
                    let tmp = self.temp_reg()?;
                    self.lowered_prefix
                        .push(Inst::Gep(tmp, *base, record.size, width, index));
                    *base = Val::Reg(tmp);
                }
                Member::Array(bytes) | Member::Fixed(bytes, _, _) => {
                    let (ty, index) = self.typed(c)?;
                    let width = ty.integer()?;
                    if offset == 0 {
                        return Ok((*bytes, ty, index));
                    }
                    let Val::Imm(i) = index else {
                        // Keep the fixed prefix and signed, scaled array index separate.
                        // The extra register is private and cannot be named in input IR.
                        let tmp = self.defs.len();
                        if tmp >= 16384 {
                            return Err("field base exceeds register budget".into());
                        }
                        self.defs.push(None);
                        self.field_base =
                            Some(Inst::Gep(tmp, *base, 1, 64, Val::Imm(offset as u64)));
                        *base = Val::Reg(tmp);
                        return Ok((*bytes, ty, index));
                    };
                    // Convert the signed index to a single byte displacement.
                    let delta = crate::runtime::signed(i, width)
                        .checked_mul(*bytes as i64)
                        .and_then(|d| d.checked_add(offset as i64))
                        .ok_or("array field displacement overflow")?;
                    return Ok((1, Ty::Int(64), Val::Imm(delta as u64)));
                }
            }
        }
    }

    fn heap_call(
        &mut self,
        c: &mut Cursor<'_>,
        name: &str,
        ret: Ty,
        dst: Option<usize>,
    ) -> Parsed<Inst> {
        if !self.lp64 || self.globals.contains_key(name) {
            return Err("expected external LP64 allocator".into());
        }
        let (expected, params): (Ty, &[Ty]) = match name {
            "malloc" => (Ty::Ptr, &[Ty::Int(64)]),
            "calloc" => (Ty::Ptr, &[Ty::Int(64), Ty::Int(64)]),
            "realloc" => (Ty::Ptr, &[Ty::Ptr, Ty::Int(64)]),
            "free" => (Ty::Void, &[Ty::Ptr]),
            _ => return Err("unknown allocation function".into()),
        };
        if ret != expected || (ret == Ty::Void) != dst.is_none() {
            return Err("allocator return type or destination mismatch".into());
        }
        c.expect("(")?;
        let mut args = [Val::Imm(0); 2];
        for (i, &ty) in params.iter().enumerate() {
            if i != 0 {
                c.expect(",")?;
            }
            if c.ty()? != ty {
                return Err("allocator argument type mismatch".into());
            }
            c.attributes()?;
            args[i] = self.value(c, ty)?;
        }
        c.expect(")")?;
        if c.0.trim_start().starts_with('#') {
            c.name('#')?
                .parse::<u32>()
                .map_err(|_| "expected attribute group number")?;
        }
        c.end()?;
        let [a, b] = args;
        if name == "free" {
            return Ok(Inst::Free(a));
        }
        let d = self.define(dst, Ty::Ptr)?;
        Ok(match name {
            "malloc" => Inst::Malloc(d, a),
            "calloc" => Inst::Calloc(d, a, b),
            _ => Inst::Realloc(d, a, b),
        })
    }

    fn memory_intrinsic(&mut self, c: &mut Cursor<'_>, kind: &str, width: u32) -> Parsed<Inst> {
        c.expect("(")?;
        let mut values = [Val::Imm(0); 4];
        let source = if kind == "memset" {
            Ty::Int(8)
        } else {
            Ty::Ptr
        };
        for (idx, ty) in [Ty::Ptr, source, Ty::Int(width), Ty::Int(1)]
            .into_iter()
            .enumerate()
        {
            if idx > 0 {
                c.expect(",")?;
            }
            if c.ty()? != ty {
                return Err("memory intrinsic argument type mismatch".into());
            }
            c.attributes()?;
            values[idx] = self.value(c, ty)?;
        }
        c.expect(")")?;
        if c.0.trim_start().starts_with('#') {
            c.next()?;
        }
        c.end()?;
        let [dest, src, len, vol] = values;
        if vol != Val::Imm(0) {
            return Err("volatile memory intrinsic".into());
        }
        Ok(if kind == "memset" {
            Inst::Fill(dest, src, len)
        } else {
            Inst::Copy(dest, src, len, kind == "memmove")
        })
    }

    fn inst(&mut self, line: &str) -> Parsed<Inst> {
        let mut c = Cursor(line);
        let dst = if line.starts_with('%') {
            let d = self.reg(&mut c)?;
            c.expect("=")?;
            Some(d)
        } else {
            None
        };
        if matches!(c.peek(), Some("tail" | "notail")) {
            c.next()?;
            if c.peek() != Some("call") {
                return Err("expected call".into());
            }
        }
        let op = c.next()?;
        if vector::uses_wide_words(op, c) {
            return self.wide_inst(op, c, dst);
        }
        if dst.is_some() && matches!(op, "ret" | "br" | "store" | "fence" | "unreachable") {
            return Err("void instruction has a result".into());
        }
        if matches!(op, "fence" | "cmpxchg" | "atomicrmw")
            || (matches!(op, "load" | "store") && c.take("atomic"))
        {
            return self.atomic_inst(op, c, dst);
        }
        if !matches!(op, "select" | "alloca" | "getelementptr") && c.0.trim_start().starts_with('<')
        {
            if op == "bitcast" {
                return self.vector_bitcast(c, dst, None);
            }
            return self.vector_inst(op, c, dst);
        }
        if matches!(op, "insertvalue" | "extractvalue")
            || (matches!(op, "phi" | "load" | "store" | "ret") && c.peek() == Some("{"))
        {
            return self.aggregate_inst(op, c, dst, false);
        }
        let ins = match op {
            "\x01strtod" => {
                let src = self.pointer(&mut c)?;
                c.expect(",")?;
                Inst::Strtod(self.define(dst, Ty::Float(64))?, src, self.pointer(&mut c)?)
            }
            "\x01heap" => {
                let sig = &self.body.sig;
                return self.heap_call(&mut c, sig.name, sig.ret, dst);
            }
            "va_arg" => self.va_arg(&mut c, dst)?,
            "unreachable" => Inst::Unreachable,
            "\x01catch.edges" => {
                int_literal(c.next()?, 32)?;
                Inst::Nop
            }
            "\x01catchpad" => {
                self.define(dst, Ty::Void)?;
                Inst::Nop
            }
            "\x01exception.alloc" => Inst::Malloc(self.define(dst, Ty::Ptr)?, Val::Imm(4)),
            "\x01exception.free" if dst.is_none() => Inst::Free(self.pointer(&mut c)?),
            "\x01exception.value" => {
                Inst::CatchValue(self.define(dst, Ty::Ptr)?, self.pointer(&mut c)?)
            }
            "\x01exception.tag" if dst.is_none() => {
                let tag = int_literal(c.next()?, 8)? as u8;
                let bytes = int_literal(c.next()?, 8)? as u8;
                Inst::ExceptionTag(self.pointer(&mut c)?, tag, bytes)
            }
            "\x01landing" => {
                let mask = int_literal(c.next()?, 16)? as u16;
                let default = int_literal(c.next()?, 8)? as u8;
                let selector = self.temp_reg()?;
                let object = self.temp_reg()?;
                let record = self.define(dst, Ty::Void)?;
                self.records.insert(
                    record,
                    aggregate::Record {
                        types: vec![Ty::Ptr, Ty::Int(32)],
                        fields: vec![Some(Val::Reg(object)), Some(Val::Reg(selector))],
                    },
                );
                Inst::Landing(
                    object,
                    selector,
                    mask,
                    (default != u8::MAX).then_some(default),
                )
            }
            "\x01resume" if dst.is_none() => {
                let fields = self.record_operand(&mut c, &[Ty::Ptr, Ty::Int(32)])?;
                if fields[1].is_none() {
                    return Err("missing exception selector".into());
                }
                Inst::Raise(fields[0].ok_or("missing exception object")?)
            }
            "\x01raise" if dst.is_none() => Inst::Raise(self.pointer(&mut c)?),
            "\x01invoke" => return self.invoke(line),
            "freeze" => {
                let ty = c.ty()?;
                // LLVM permits any fixed value here. Zero is valid for the
                // scalar integer, IEEE and default pointer types we accept.
                let v = if c.take("poison") || c.take("undef") {
                    Val::Imm(0)
                } else {
                    self.value(&mut c, ty)?
                };
                Inst::Freeze(self.define(dst, ty)?, v)
            }
            "add" | "sub" | "mul" | "sdiv" | "udiv" | "srem" | "urem" | "and" | "or" | "xor"
            | "shl" | "ashr" | "lshr" => {
                let total = matches!(
                    op,
                    "add" | "sub" | "mul" | "and" | "or" | "xor" | "shl" | "lshr" | "ashr"
                ) && !matches!(c.peek(), Some("nuw" | "nsw" | "exact" | "disjoint"));
                while matches!(c.peek(), Some("nuw" | "nsw" | "exact" | "disjoint")) {
                    c.next()?;
                }
                if c.0.trim_start().starts_with('<') {
                    return self.vector_inst(op, c, dst);
                }
                let t = c.ty()?;
                let w = t.integer()?;
                let x = if total {
                    self.merge_operand(&mut c, t)?
                } else {
                    self.value(&mut c, t)?
                };
                c.expect(",")?;
                let y = if total {
                    self.merge_operand(&mut c, t)?
                } else {
                    self.value(&mut c, t)?
                };
                let d = self.define(dst, t)?;
                if x == Val::Poison || y == Val::Poison {
                    // Reuse the same payload and flag lowering as a poison select.
                    Inst::Select(d, Val::Imm(1), Val::Poison, Val::Imm(0))
                } else {
                    Inst::Bin(d, op.into(), w, x, y)
                }
            }
            "fneg" => {
                let t = c.ty()?;
                let x = self.merge_operand(&mut c, t)?;
                Inst::Unary(self.define(dst, t)?, op.into(), t.float_width()?, x)
            }
            "fadd" | "fsub" | "fmul" | "fdiv" | "frem" => {
                let t = c.ty()?;
                let x = self.merge_operand(&mut c, t)?;
                c.expect(",")?;
                let y = self.merge_operand(&mut c, t)?;
                Inst::Bin(self.define(dst, t)?, op.into(), t.float_width()?, x, y)
            }
            "fcmp" => {
                let pred = c.next()?;
                if !matches!(
                    pred,
                    "false"
                        | "oeq"
                        | "ogt"
                        | "oge"
                        | "olt"
                        | "ole"
                        | "one"
                        | "ord"
                        | "ueq"
                        | "ugt"
                        | "uge"
                        | "ult"
                        | "ule"
                        | "une"
                        | "uno"
                        | "true"
                ) {
                    return Err("unknown float comparison".into());
                }
                if c.0.trim_start().starts_with('<') {
                    return self.vector_compare(&format!("f{pred}"), c, dst);
                }
                let t = c.ty()?;
                let x = self.merge_operand(&mut c, t)?;
                c.expect(",")?;
                let y = self.merge_operand(&mut c, t)?;
                Inst::Cmp(
                    self.define(dst, Ty::Int(1))?,
                    format!("f{pred}"),
                    t.float_width()?,
                    x,
                    y,
                )
            }
            "bitextract" | "bitinsert" => self.byte_field(op, &mut c, dst)?,
            "ptrtoaddr" => {
                let (from, x) = self.typed(&mut c)?;
                c.expect("to")?;
                let to = c.ty()?;
                if !matches!(from, Ty::Ptr | Ty::Addr1) || to != Ty::Int(64) {
                    return Err("expected flat pointer and i64 address index".into());
                }
                // Keep the address conversion distinct from a space change.
                // Negative intermediate offsets may still be used by GEP.
                Inst::Cast(self.define(dst, to)?, op.into(), 64, x, 64)
            }
            "addrspacecast" => {
                let (from, x) = self.typed(&mut c)?;
                c.expect("to")?;
                let to = c.ty()?;
                if !address_pair(from, to) {
                    return Err("expected distinct compatible pointer address spaces".into());
                }
                // The target gate validates flat, integral 64-bit representations.
                Inst::Cast(self.define(dst, to)?, "bitcast".into(), 64, x, 64)
            }
            "fptoui" | "fptosi" | "uitofp" | "sitofp" | "fptrunc" | "fpext" | "bitcast"
            | "ptrtoint" | "inttoptr" => {
                if op == "uitofp" {
                    // As with zext, only defined inputs satisfying the promise are in scope.
                    c.take("nneg");
                }
                let from = if op == "bitcast" {
                    c.field_ty()?
                } else {
                    c.ty()?
                };
                let x = self.value(&mut c, from)?;
                c.expect("to")?;
                if op == "bitcast" && c.0.trim_start().starts_with('<') {
                    return self.vector_bitcast(c, dst, Some((from, x)));
                }
                let to = if op == "bitcast" {
                    c.field_ty()?
                } else {
                    c.ty()?
                };
                let valid = match (op, from, to) {
                    ("fptoui" | "fptosi", Ty::Float(_), Ty::Int(_))
                    | ("uitofp" | "sitofp", Ty::Int(_), Ty::Float(_))
                    | ("fptrunc", Ty::Float(64), Ty::Float(32))
                    | ("fpext", Ty::Float(32), Ty::Float(64)) => true,
                    ("ptrtoint", Ty::Ptr, Ty::Int(64)) | ("inttoptr", Ty::Int(64), Ty::Ptr) => true,
                    ("bitcast", a, b) => {
                        a == b
                            || (!matches!(a, Ty::Ptr | Ty::Addr1 | Ty::Void)
                                && !matches!(b, Ty::Ptr | Ty::Addr1 | Ty::Void)
                                && a.bits() == b.bits())
                    }
                    _ => false,
                };
                if !valid {
                    return Err(match op {
                        "ptrtoint" | "inttoptr" => "expected ptr and i64",
                        "bitcast" => "invalid bitcast",
                        _ => "invalid floating cast",
                    }
                    .into());
                }
                Inst::Cast(self.define(dst, to)?, op.into(), from.bits(), x, to.bits())
            }
            "icmp" => {
                c.take("samesign");
                let pred = c.next()?;
                if !matches!(
                    pred,
                    "eq" | "ne" | "sgt" | "sge" | "slt" | "sle" | "ugt" | "uge" | "ult" | "ule"
                ) {
                    return Err("unknown comparison".into());
                }
                if c.0.trim_start().starts_with('<') {
                    return self.vector_compare(pred, c, dst);
                }
                let (t, x) = self.typed(&mut c)?;
                c.expect(",")?;
                let y = self.value(&mut c, t)?;
                if matches!(t, Ty::Float(_)) {
                    return Err("icmp cannot compare floats".into());
                }
                let pred = if matches!(t, Ty::Ptr | Ty::Addr1) {
                    if pred.starts_with('s') {
                        return Err("signed pointer comparisons unsupported".into());
                    }
                    if pred.starts_with('u') && [x, y].contains(&Val::Imm(0)) {
                        return Err("ordered null pointer comparisons unsupported".into());
                    }
                    format!("p{pred}")
                } else {
                    pred.into()
                };
                Inst::Cmp(self.define(dst, Ty::Int(1))?, pred, t.bits(), x, y)
            }
            "zext" | "sext" | "trunc" => {
                while matches!(c.peek(), Some("nneg" | "nuw" | "nsw")) {
                    c.next()?;
                }
                if c.0.trim_start().starts_with('<') {
                    return self.vector_inst(op, c, dst);
                }
                let (from, x) = self.typed(&mut c)?;
                c.expect("to")?;
                let to = c.ty()?;
                let (a, b) = (from.integer()?, to.integer()?);
                if a == b || (op == "trunc") != (a > b) {
                    return Err("invalid cast widths".into());
                }
                Inst::Cast(self.define(dst, to)?, op.into(), a, x, b)
            }
            "select" => {
                if c.0.trim_start().starts_with('<') {
                    return self.vector_select(c, dst, None);
                }
                c.expect("i1")?;
                let cond = if c.take("undef") {
                    Val::Imm(0)
                } else {
                    self.value(&mut c, Ty::Int(1))?
                };
                c.expect(",")?;
                if c.0.trim_start().starts_with('<') {
                    return self.vector_select(c, dst, Some(cond));
                }
                let t = c.field_ty()?;
                let x = self.merge_operand(&mut c, t)?;
                c.expect(",")?;
                let other = c.field_ty()?;
                let y = self.merge_operand(&mut c, other)?;
                if t != other {
                    return Err("select types differ".into());
                }
                Inst::Select(self.define(dst, t)?, cond, x, y)
            }
            "phi" => {
                let t = c.field_ty()?;
                let mut pairs = Vec::new();
                loop {
                    c.expect("[")?;
                    let v = self.merge_operand(&mut c, t)?;
                    c.expect(",")?;
                    let pred = self.label(&mut c)?;
                    if matches!(v, Val::Reg(_)) {
                        let u = self.uses.last_mut().ok_or("missing phi use")?;
                        u.block = pred;
                        u.pos = usize::MAX;
                        u.edge_to = Some(self.block);
                    }
                    c.expect("]")?;
                    pairs.push((pred, v));
                    if !c.take(",") {
                        break;
                    }
                }
                Inst::Phi(self.define(dst, t)?, pairs)
            }
            "alloca" => {
                let bytes = c.resolve_storage(self.layout, self.types)?.size;
                let mut count = c;
                if count.take(",") && count.peek() != Some("align") {
                    let (kind, n) = self.typed(&mut count)?;
                    if !matches!(kind, Ty::Int(1..=64)) {
                        return Err("expected integer alloca count".into());
                    }
                    c = count;
                    c.memory_suffix()?;
                    Inst::StackArray(self.define(dst, Ty::Ptr)?, bytes, n)
                } else {
                    c.memory_suffix()?;
                    Inst::Alloca(self.define(dst, Ty::Ptr)?, bytes)
                }
            }
            "load" => {
                let t = c.ty()?;
                t.access_bytes()?;
                c.expect(",")?;
                let (_, p) = self.memory_pointer(&mut c)?;
                c.memory_suffix()?;
                Inst::Load(self.define(dst, t)?, t.bits(), p)
            }
            "store" => {
                let (t, v) = self.typed(&mut c)?;
                t.access_bytes()?;
                c.expect(",")?;
                let (_, p) = self.memory_pointer(&mut c)?;
                c.memory_suffix()?;
                Inst::Store(t.bits(), v, p)
            }
            "getelementptr" => {
                while matches!(c.peek(), Some("inbounds" | "nuw" | "nusw")) {
                    c.next()?;
                }
                // Keep the innermost array intact so record layout and tail
                // padding still come from the normal storage resolver.
                let mut outer = Vec::new();
                while c.peek() == Some("[") {
                    let mut row = c;
                    row.expect("[")?;
                    let count = row
                        .next()?
                        .parse::<usize>()
                        .map_err(|_| "invalid array length")?;
                    row.expect("x")?;
                    if row.peek() != Some("[") {
                        break;
                    }
                    if outer.len() >= 15 {
                        return Err("GEP array nesting limit".into());
                    }
                    outer.push(count);
                    c = row;
                }
                let storage = c.resolve_storage(self.layout, self.types)?;
                let mut stride = storage.size;
                for dim in outer.iter_mut().rev() {
                    c.expect("]")?;
                    let count = *dim;
                    *dim = stride;
                    stride = gep_array_span(count, stride)?;
                }
                c.expect(",")?;
                let (space, mut p) = self.memory_pointer(&mut c)?;
                c.expect(",")?;
                let (mut t, mut i) = self.typed(&mut c)?;
                // A partial projection can stop at any dimension. Keep the
                // signed width and offset checks of each index separate.
                for row_size in outer {
                    if !c.take(",") {
                        break;
                    }
                    let width = t.integer()?;
                    if i != Val::Imm(0) {
                        let tmp = self.temp_reg()?;
                        self.lowered_prefix
                            .push(Inst::Gep(tmp, p, stride, width, i));
                        p = Val::Reg(tmp);
                    }
                    stride = row_size;
                    (t, i) = self.typed(&mut c)?;
                }
                if c.take(",") {
                    let base_width = t.integer()?;
                    if i != Val::Imm(0) {
                        // Step over whole arrays or padded records.
                        let tmp = self.temp_reg()?;
                        self.lowered_prefix
                            .push(Inst::Gep(tmp, p, stride, base_width, i));
                        p = Val::Reg(tmp);
                    }
                    if let Some((elem, name)) = &storage.element {
                        stride = *elem;
                        (t, i) = self.typed(&mut c)?;
                        if let Some(name) = name
                            && c.take(",")
                        {
                            let record = self
                                .types
                                .get(name.as_str())
                                .ok_or("unknown array record")?;
                            let tmp = self.temp_reg()?;
                            self.lowered_prefix
                                .push(Inst::Gep(tmp, p, stride, t.integer()?, i));
                            p = Val::Reg(tmp);
                            (stride, t, i) = self.project(&mut c, record, &mut p)?;
                        }
                    } else {
                        (stride, t, i) = self.project(&mut c, &storage, &mut p)?;
                    }
                }
                Inst::Gep(self.define(dst, space)?, p, stride, t.integer()?, i)
            }
            "call" => {
                let fast = c.take("fastcc");
                if !fast {
                    c.take("ccc");
                }
                c.attributes()?;
                if c.peek() == Some("{") {
                    return self.aggregate_inst(op, c, dst, fast);
                }
                let ret = c.ret_ty()?;
                if !fast && c.take("asm") {
                    return self.tied_register(c, dst, ret);
                }
                if c.peek() == Some("(") {
                    return self.variadic_call(&mut c, ret, dst, fast);
                }
                if c.0.trim_start().starts_with('%') {
                    let callee = self.value(&mut c, Ty::Ptr)?;
                    c.expect("(")?;
                    let mut args = Vec::new();
                    let mut types = Vec::new();
                    let mut passing = Vec::new();
                    if !c.take(")") {
                        loop {
                            if args.len() >= 256 {
                                return Err("too many indirect arguments".into());
                            }
                            let ty = c.ty()?;
                            passing.push(c.record_passing(ty)?);
                            args.push(self.value(&mut c, ty)?);
                            types.push(ty);
                            if c.take(")") {
                                break;
                            }
                            c.expect(",")?;
                        }
                    }
                    if c.0.trim_start().starts_with('#') {
                        c.next()?;
                    }
                    c.end()?;
                    let mut targets = vec![];
                    for &(id, sig) in self.signatures.values() {
                        if !sig.variadic
                            && sig.pair.is_none()
                            && sig.passing == passing
                            && sig.fast == fast
                            && sig.ret == ret
                            && sig.args.iter().map(|a| a.1).eq(types.iter().copied())
                        {
                            targets.push(id);
                            if targets.len() > 64 {
                                return Err("too many matching indirect targets".into());
                            }
                        }
                    }
                    if targets.is_empty() {
                        return Err("no matching indirect target".into());
                    }
                    if ret != Ty::Void {
                        self.define(dst, ret)?;
                    } else if dst.is_some() {
                        return Err("void call has result".into());
                    }
                    return Ok(Inst::Indirect(dst, callee, targets, args));
                }
                let name = c.name('@')?;
                if matches!(
                    name,
                    "llvm.stacksave"
                        | "llvm.stacksave.p0"
                        | "llvm.stackrestore"
                        | "llvm.stackrestore.p0"
                ) {
                    if fast || self.signatures.contains_key(name) {
                        return Err("invalid stack intrinsic".into());
                    }
                    c.expect("(")?;
                    let instruction = if name.starts_with("llvm.stacksave") && ret == Ty::Ptr {
                        Inst::StackSave(self.define(dst, Ty::Ptr)?)
                    } else if name.starts_with("llvm.stackrestore")
                        && ret == Ty::Void
                        && dst.is_none()
                    {
                        Inst::StackRestore(self.pointer(&mut c)?)
                    } else {
                        return Err("invalid stack intrinsic signature".into());
                    };
                    c.expect(")")?;
                    if c.peek().is_some_and(|arg| arg.starts_with('#')) {
                        c.next()?[1..]
                            .parse::<u32>()
                            .map_err(|_| "invalid attribute group")?;
                    }
                    c.end()?;
                    return Ok(instruction);
                }
                if matches!(
                    name,
                    "llvm.va_start"
                        | "llvm.va_start.p0"
                        | "llvm.va_end"
                        | "llvm.va_end.p0"
                        | "llvm.va_copy"
                        | "llvm.va_copy.p0"
                        | "llvm.va_copy.p0.p0"
                ) {
                    if !self.sysv
                        || fast
                        || ret != Ty::Void
                        || dst.is_some()
                        || self.signatures.contains_key(name)
                    {
                        return Err("unsupported va intrinsic ABI".into());
                    }
                    return self.va_intrinsic(&mut c, name);
                }
                if !self.signatures.contains_key(name)
                    && matches!(name, "malloc" | "calloc" | "realloc" | "free")
                {
                    if fast {
                        return Err("allocator requires C calling convention".into());
                    }
                    return self.heap_call(&mut c, name, ret, dst);
                }
                if !self.signatures.contains_key(name)
                    && matches!(
                        (name, ret),
                        ("abs", Ty::Int(32)) | ("labs", Ty::Int(32 | 64)) | ("llabs", Ty::Int(64))
                    )
                {
                    return self.unary_call(&mut c, dst, "c_abs", ret);
                }
                if let Some(intrinsic) = name.strip_prefix("llvm.") {
                    if intrinsic == "load.relative.i64" {
                        if fast
                            || ret != Ty::Ptr
                            || self.signatures.contains_key(name)
                            || self.globals.contains_key(name)
                        {
                            return Err("invalid relative load signature".into());
                        }
                        return self.relative_load(c, dst);
                    }
                    if matches!(intrinsic, "prefetch.p0" | "experimental.noalias.scope.decl") {
                        if fast
                            || dst.is_some()
                            || ret != Ty::Void
                            || self.signatures.contains_key(name)
                        {
                            return Err("invalid hint intrinsic signature".into());
                        }
                        c.expect("(")?;
                        if intrinsic == "prefetch.p0" {
                            c.expect("ptr")?;
                            c.attributes()?;
                            self.value(&mut c, Ty::Ptr)?;
                            // Read/write, locality and cache type are immargs.
                            for max in [1, 3, 1] {
                                c.expect(",")?;
                                c.expect("i32")?;
                                c.attributes()?;
                                if int_literal(c.next()?, 32)? > max {
                                    return Err("invalid prefetch hint".into());
                                }
                            }
                        } else {
                            c.expect("metadata")?;
                            c.name('!')?
                                .parse::<u32>()
                                .map_err(|_| "expected numbered scope")?;
                        }
                        c.expect(")")?;
                        if c.0.trim_start().starts_with('#') {
                            c.name('#')?
                                .parse::<u32>()
                                .map_err(|_| "invalid attribute group")?;
                        }
                        c.end()?;
                        // Neither hint reads memory or changes a guest value.
                        return Ok(Inst::Nop);
                    }
                    if matches!(intrinsic, "assume" | "trap") {
                        if fast
                            || dst.is_some()
                            || ret != Ty::Void
                            || self.signatures.contains_key(name)
                        {
                            return Err(format!("invalid {intrinsic} signature"));
                        }
                        c.expect("(")?;
                        let condition = if intrinsic == "trap" {
                            None
                        } else {
                            c.expect("i1")?;
                            c.attributes()?;
                            Some(self.value(&mut c, Ty::Int(1))?)
                        };
                        c.expect(")")?;
                        if c.0.trim_start().starts_with('#') {
                            c.name('#')?
                                .parse::<u32>()
                                .map_err(|_| "invalid attribute group")?;
                        }
                        c.end()?;
                        let Some(condition) = condition else {
                            return Ok(Inst::Guard(Val::Imm(1)));
                        };
                        let neg = self.temp_reg()?;
                        self.lowered_prefix.push(Inst::Cmp(
                            neg,
                            "eq".into(),
                            1,
                            condition,
                            Val::Imm(0),
                        ));
                        return Ok(Inst::Guard(Val::Reg(neg)));
                    }
                    if let Some(suffix) = intrinsic.strip_prefix("is.fpclass.") {
                        if fast || self.signatures.contains_key(name) || ret != Ty::Int(1) {
                            return Err("invalid fpclass signature".into());
                        }
                        c.expect("(")?;
                        let ty = c.ty()?;
                        let width = ty.float_width()?;
                        if !matches!((width, suffix), (32, "f32") | (64, "f64")) {
                            return Err("invalid fpclass precision".into());
                        }
                        c.attributes()?;
                        let x = self.merge_operand(&mut c, ty)?;
                        c.expect(",")?;
                        c.expect("i32")?;
                        c.attributes()?;
                        let classes = int_literal(c.next()?, 32)?;
                        if classes > 1023 {
                            return Err("invalid fpclass mask".into());
                        }
                        c.expect(")")?;
                        if c.0.trim_start().starts_with('#') {
                            c.name('#')?
                                .parse::<u32>()
                                .map_err(|_| "invalid attribute group")?;
                        }
                        c.end()?;
                        return Ok(Inst::Cmp(
                            self.define(dst, ret)?,
                            "is.fpclass".into(),
                            width,
                            x,
                            Val::Imm(classes),
                        ));
                    }
                    if let Some(kind) = intrinsic.strip_prefix("vector.reduce.") {
                        if fast || self.signatures.contains_key(name) {
                            return Err("invalid vector reduction declaration".into());
                        }
                        return self.vector_reduce(kind, c, dst, ret);
                    }
                    if let Some((
                        op @ ("fabs" | "copysign" | "sqrt" | "floor" | "ceil" | "trunc" | "round"
                        | "roundeven"),
                        suffix,
                    )) = intrinsic.split_once('.')
                    {
                        if fast || self.signatures.contains_key(name) {
                            return Err("invalid floating intrinsic declaration".into());
                        }
                        return self.float_intrinsic(c, dst, ret, op, suffix);
                    }
                    if let Some(("fma" | "fmuladd", suffix)) = intrinsic.split_once('.') {
                        if fast || self.signatures.contains_key(name) {
                            return Err("invalid multiply-add declaration".into());
                        }
                        let width = ret.float_width()?;
                        if !matches!((width, suffix), (32, "f32") | (64, "f64")) {
                            return Err("invalid multiply-add precision".into());
                        }
                        c.expect("(")?;
                        let mut args = [Val::Imm(0); 3];
                        for (idx, v) in args.iter_mut().enumerate() {
                            if idx > 0 {
                                c.expect(",")?;
                            }
                            if c.ty()? != ret {
                                return Err("multiply-add argument type mismatch".into());
                            }
                            c.attributes()?;
                            *v = self.merge_operand(&mut c, ret)?;
                        }
                        c.expect(")")?;
                        if c.0.trim_start().starts_with('#') {
                            c.next()?;
                        }
                        c.end()?;
                        // llvm.fmuladd permits fusion. Select it consistently, including
                        // on hosts where native code would round the product separately.
                        let [a, b, z] = args;
                        return Ok(Inst::Fma(self.define(dst, ret)?, width, a, b, z));
                    }
                    if matches!(intrinsic, "lifetime.start.p0" | "lifetime.end.p0") {
                        if dst.is_some() || ret != Ty::Void {
                            return Err("invalid lifetime marker".into());
                        }
                        c.expect("(")?;
                        if c.take("i64") {
                            c.attributes()?;
                            if !matches!(self.value(&mut c, Ty::Int(64))?, Val::Imm(_)) {
                                return Err("expected constant lifetime size".into());
                            }
                            c.expect(",")?;
                        }
                        c.expect("ptr")?;
                        c.attributes()?;
                        self.value(&mut c, Ty::Ptr)?;
                        c.expect(")")?;
                        if c.0.trim_start().starts_with('#') {
                            c.next()?;
                        }
                        c.end()?;
                        // Frame allocation already spans each valid use. Do not reclaim
                        // or reuse storage earlier on the basis of lifetime hints.
                        return Ok(Inst::Nop);
                    }
                    let (kind, width) =
                        intrinsic.split_once(".i").ok_or("unsupported intrinsic")?;
                    if matches!(kind, "memcpy.p0.p0" | "memmove.p0.p0" | "memset.p0") {
                        let op = match kind {
                            "memset.p0" => "memset",
                            "memmove.p0.p0" => "memmove",
                            _ => "memcpy",
                        };
                        let w = width.parse::<u32>().map_err(|_| "invalid length width")?;
                        if dst.is_some() || ret != Ty::Void || !(1..=64).contains(&w) {
                            return Err("invalid memory intrinsic signature".into());
                        }
                        return self.memory_intrinsic(&mut c, op, w);
                    }
                    let w = ret.integer()?;
                    if matches!(kind, "smulh" | "umulh")
                        && (fast || width != w.to_string() || self.signatures.contains_key(name))
                    {
                        return Err("invalid multiply-high signature".into());
                    }
                    if matches!(kind, "scmp" | "ucmp") {
                        let (result, input) =
                            width.split_once(".i").ok_or("missing comparison width")?;
                        let bits = input
                            .parse::<u32>()
                            .map_err(|_| "invalid comparison width")?;
                        if fast
                            || w < 2
                            || result != w.to_string()
                            || !(1..=64).contains(&bits)
                            || input != bits.to_string()
                            || self.signatures.contains_key(name)
                        {
                            return Err("invalid three-way comparison signature".into());
                        }
                        return self.three_way(&mut c, dst, ret, bits, kind == "scmp");
                    }
                    if matches!(
                        kind,
                        "fshl"
                            | "fshr"
                            | "sadd.sat"
                            | "ssub.sat"
                            | "sshl.sat"
                            | "ushl.sat"
                            | "expect"
                            | "expect.with.probability"
                    ) {
                        if fast || width != w.to_string() || self.signatures.contains_key(name) {
                            return Err("invalid integer intrinsic signature".into());
                        }
                        return self.integer_intrinsic(&mut c, dst, ret, kind);
                    }
                    if matches!(
                        kind,
                        "abs" | "ctlz" | "cttz" | "ctpop" | "bswap" | "bitreverse"
                    ) && width.parse::<u32>() == Ok(w)
                    {
                        return self.unary_call(&mut c, dst, kind, ret);
                    }
                    if !matches!(
                        kind,
                        "smax"
                            | "smin"
                            | "umax"
                            | "umin"
                            | "uadd.sat"
                            | "usub.sat"
                            | "umulh"
                            | "smulh"
                    ) || width.parse::<u32>() != Ok(w)
                    {
                        return Err("unsupported intrinsic or invalid width".into());
                    }
                    c.expect("(")?;
                    let mut args = [Val::Imm(0); 2];
                    for (idx, value) in args.iter_mut().enumerate() {
                        if idx != 0 {
                            c.expect(",")?;
                        }
                        if c.ty()? != ret {
                            return Err("intrinsic argument type mismatch".into());
                        }
                        c.attributes()?;
                        *value = self.value(&mut c, ret)?;
                    }
                    c.expect(")")?;
                    if c.0.trim_start().starts_with('#') {
                        c.next()?;
                    }
                    c.end()?;
                    return Ok(Inst::Bin(
                        self.define(dst, ret)?,
                        kind.into(),
                        w,
                        args[0],
                        args[1],
                    ));
                }
                let &(id, sig) = self.signatures.get(name).ok_or("unresolved call")?;
                if sig.variadic {
                    return Err("expected explicit variadic signature".into());
                }
                if sig.fast != fast {
                    return Err("call convention mismatch".into());
                }
                if sig.pair.is_some() || sig.ret != ret {
                    return Err("call result type mismatch".into());
                }
                c.expect("(")?;
                let mut args = Vec::new();
                for &(_, t) in &sig.args {
                    if !args.is_empty() {
                        c.expect(",")?;
                    }
                    if c.ty()? != t {
                        return Err("call argument type mismatch".into());
                    }
                    if sig.discard_poison(args.len(), &mut c) {
                        args.push(Val::Imm(0));
                        continue;
                    }
                    if c.record_passing(t)? != sig.passing[args.len()] {
                        return Err("call record parameter mismatch".into());
                    }
                    args.push(self.value(&mut c, t)?);
                }
                c.expect(")")?;
                if c.0.trim_start().starts_with('#') {
                    c.next()?;
                }
                if ret != Ty::Void {
                    self.define(dst, ret)?;
                } else if dst.is_some() {
                    return Err("void call has result".into());
                }
                Inst::Call(dst, id, args)
            }
            "ret" => {
                let t = c.ret_ty()?;
                if self.body.sig.pair.is_some() || t != self.body.sig.ret {
                    return Err("return type mismatch".into());
                }
                Inst::Ret(if t == Ty::Void {
                    None
                } else {
                    Some(self.value(&mut c, t)?)
                })
            }
            "br" => {
                if c.take("label") {
                    Inst::Br(self.label(&mut c)?)
                } else {
                    c.expect("i1")?;
                    let v = self.value(&mut c, Ty::Int(1))?;
                    c.expect(",")?;
                    c.expect("label")?;
                    let a = self.label(&mut c)?;
                    c.expect(",")?;
                    c.expect("label")?;
                    Inst::Cond(v, a, self.label(&mut c)?)
                }
            }
            _ => return Err("unsupported instruction".into()),
        };
        c.end()?;
        Ok(ins)
    }
}

struct Switch {
    selector: Val,
    width: u32,
    cases: Vec<(Val, usize)>,
    // An indirect branch without an explicit default traps on a miss.
    default: Option<usize>,
}

// Validate the original SSA graph first. A PHI may have several equal operands
// for a single predecessor when multiple switch cases share a target. Reassign
// each such operand to the comparison block that now owns the incoming edge.
fn lower_switches(
    blocks: &mut Vec<Vec<Inst>>,
    mut regs: usize,
    switches: Vec<(usize, Switch)>,
) -> Parsed<usize> {
    let mut owners: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for (origin, s) in switches {
        if s.cases.is_empty() {
            continue;
        }
        let extra = s.cases.len() - 1 + usize::from(s.default.is_none());
        if blocks.len() + extra > BLOCK_LIMIT || regs + s.cases.len() > 16384 {
            return Err("switch exceeds lowered function limits".into());
        }
        blocks[origin].pop();
        let default = s.default.unwrap_or_else(|| {
            blocks.push(vec![Inst::Unreachable]);
            blocks.len() - 1
        });
        let mut here = origin;
        let count = s.cases.len();
        for (j, (value, target)) in s.cases.into_iter().enumerate() {
            let next = if j + 1 == count {
                default
            } else {
                blocks.push(Vec::new());
                blocks.len() - 1
            };
            blocks[here].push(Inst::Cmp(regs, "eq".into(), s.width, s.selector, value));
            blocks[here].push(Inst::Cond(Val::Reg(regs), target, next));
            owners.entry((origin, target)).or_default().push(here);
            if j + 1 == count {
                owners.entry((origin, next)).or_default().push(here);
            }
            regs += 1;
            here = next;
        }
    }
    for (target, block) in blocks.iter_mut().enumerate() {
        for inst in block {
            let Inst::Phi(_, arms) = inst else { break };
            let mut occurrence = BTreeMap::new();
            for (pred, _) in arms.iter_mut() {
                if let Some(list) = owners.get(&(*pred, target)) {
                    let i = occurrence.entry(*pred).or_insert(0usize);
                    *pred = *list.get(*i).ok_or("lost switch edge")?;
                    *i += 1;
                }
            }
            arms.sort_by_key(|p| p.0);
            arms.dedup();
        }
    }
    Ok(regs)
}

impl Decoder<'_, '_> {
    fn switch(&mut self, lines: &[Source<'_>]) -> Parsed<Switch> {
        let text = lines.iter().map(|x| x.1).collect::<Vec<_>>().join(" ");
        let mut c = Cursor(&text);
        c.expect("switch")?;
        let (ty, selector) = self.typed(&mut c)?;
        let width = ty.integer()?;
        c.expect(",")?;
        c.expect("label")?;
        let default = self.label(&mut c)?;
        c.expect("[")?;
        let mut cases = Vec::new();
        let mut seen = BTreeSet::new();
        while !c.take("]") {
            let (t, val) = self.typed(&mut c)?;
            let Val::Imm(k) = val else {
                return Err("nonconstant switch case".into());
            };
            if ty != t || !seen.insert(k) || cases.len() >= 512 {
                return Err("bad, duplicate or excessive switch cases".into());
            }
            c.expect(",")?;
            c.expect("label")?;
            cases.push((val, self.label(&mut c)?));
        }
        c.end()?;
        Ok(Switch {
            selector,
            width,
            cases,
            default: Some(default),
        })
    }

    fn indirect_branch(&mut self, lines: &[Source<'_>]) -> Parsed<Switch> {
        let text = lines.iter().map(|x| x.1).collect::<Vec<_>>().join(" ");
        let mut c = Cursor(&text);
        c.expect("indirectbr")?;
        let selector = self.pointer(&mut c)?;
        c.expect(",")?;
        c.expect("[")?;
        let function = self
            .code
            .get(self.body.sig.name)
            .ok_or("missing function ID")?
            .0;
        let mut cases = Vec::new();
        let mut seen = BTreeSet::new();
        while !c.take("]") {
            if !cases.is_empty() {
                c.expect(",")?;
            }
            c.expect("label")?;
            let target = self.label(&mut c)?;
            if target == 0 || !seen.insert(target) || cases.len() >= 512 {
                return Err("invalid, duplicate or excessive indirect destinations".into());
            }
            cases.push((Val::Imm(block_token(function, target)), target));
        }
        c.end()?;
        Ok(Switch {
            selector,
            width: 64,
            cases,
            default: None,
        })
    }
}

impl Decoder<'_, '_> {
    fn decode(mut self) -> Parsed<Function> {
        let mut entry = self.record_prologue()?;
        let mut blocks = Vec::new();
        let mut edges = vec![vec![]; self.body.blocks.len()];
        let mut preds = vec![Vec::new(); self.body.blocks.len()];
        let mut switches = Vec::new();
        for (i, lines) in self.body.blocks.iter().enumerate() {
            self.block = i;
            let mut out = Vec::new();
            let mut phi_ok = i != 0;
            for (pos, &(n, line)) in lines.iter().enumerate() {
                self.pos = pos;
                self.line = n;
                if let Some(op @ ("switch" | "indirectbr" | "callbr")) = Cursor(line).peek() {
                    let switch = if op == "callbr" {
                        self.call_branch(&lines[pos..])
                    } else if op == "switch" {
                        self.switch(&lines[pos..])
                    } else {
                        self.indirect_branch(&lines[pos..])
                    }
                    .map_err(|s| format!("line {n}: {s}"))?;
                    edges[i].extend(switch.cases.iter().map(|p| p.1));
                    edges[i].extend(switch.default);
                    out.push(switch.default.map_or(Inst::Unreachable, Inst::Br));
                    switches.push((i, switch));
                    break;
                }
                let ins = self.inst(line).map_err(|s| format!("line {n}: {s}"))?;
                if matches!(ins, Inst::Phi(..)) {
                    if !phi_ok {
                        return Err(format!("line {n}: misplaced phi"));
                    }
                } else {
                    phi_ok = false;
                }
                let term = match ins {
                    Inst::Br(a) => {
                        edges[i].push(a);
                        true
                    }
                    Inst::Cond(_, a, b) => {
                        edges[i].extend([a, b]);
                        true
                    }
                    Inst::Invoke(_, _, _, normal, handler) | Inst::RaiseTo(_, normal, handler) => {
                        edges[i].extend([normal, handler]);
                        true
                    }
                    Inst::Raise(_) | Inst::Ret(_) | Inst::Unreachable => true,
                    _ => false,
                };
                if term != (pos + 1 == lines.len()) {
                    return Err(format!("line {n}: expected one final terminator"));
                }
                *self.expansion_budget = self
                    .expansion_budget
                    .checked_sub(self.lowered_prefix.len())
                    .ok_or_else(|| format!("line {n}: scalar expansion budget exceeded"))?;
                out.append(&mut self.lowered_prefix);
                if let Some(base) = self.field_base.take() {
                    out.push(base);
                }
                out.push(ins);
            }
            for &succ in &edges[i] {
                preds[succ].push(i);
            }
            blocks.push(out);
        }
        if !preds[0].is_empty() {
            return Err("back edge to entry or unreachable block".into());
        }
        for (i, block) in blocks.iter_mut().enumerate() {
            for ins in block {
                if let Inst::Phi(_, pairs) = ins {
                    pairs.sort_by_key(|p| p.0);
                    if pairs.iter().map(|p| p.0).ne(preds[i].iter().copied())
                        || pairs
                            .windows(2)
                            .any(|w| w[0].0 == w[1].0 && w[0].1 != w[1].1)
                    {
                        return Err("phi does not match predecessors".into());
                    }
                }
            }
        }
        self.resolve_vector_phis(&mut blocks)?;
        if blocks
            .iter()
            .flatten()
            .any(|i| matches!(i, Inst::Invoke(..) | Inst::RaiseTo(..) | Inst::Landing(..)))
        {
            self.validate_handlers(&blocks, &mut edges, &mut preds)?;
        }
        let dom = crate::dominance::Dominance::compute(&edges, &preds)
            .ok_or("back edge to entry or unreachable block")?;
        if let Some((reg, bytes)) = self.va_frame {
            *self.expansion_budget = self
                .expansion_budget
                .checked_sub(1)
                .ok_or("scalar expansion budget exceeded")?;
            blocks[0].insert(0, Inst::Alloca(reg, bytes));
        }
        if let Some(&(strlen, _)) = self.signatures.get("strlen") {
            string_intervals(&mut blocks, &self.uses, self.defs.len(), strlen);
        }
        for u in self.uses {
            let (t, b, pos) = self.defs[u.reg].ok_or("undefined register")?;
            if u.ty != t {
                return Err(format!("line {}: register type mismatch", u.line));
            }
            if u.reg < self.body.sig.args.len() {
                continue;
            }
            if (u.block == b && pos >= u.pos) || (u.block != b && !dom.dominates(b, u.block)) {
                return Err(format!("line {}: definition does not dominate use", u.line));
            }
        }
        let sig = &self.body.sig;
        if let Some(slot) = self.pair_slot {
            *self.expansion_budget = self
                .expansion_budget
                .checked_sub(1)
                .ok_or("scalar expansion budget exceeded")?;
            entry.push(Inst::Alloca(slot, 16));
        }
        blocks[0].splice(0..0, entry);
        let regs = lower_switches(&mut blocks, self.defs.len(), switches)?;
        Ok(Function {
            variadic: sig.variadic,
            name: sig.name.into(),
            args: sig
                .args
                .iter()
                .map(|a| a.1.bits())
                .chain(sig.variadic.then_some(64))
                .collect(),
            ret: sig.ret.bits(),
            regs: crate::poison::lower(&mut blocks, regs)?,
            blocks,
        })
    }
}

include!("cleanup.rs");
include!("callbr.rs");
include!("exceptions.rs");
include!("class_tables.rs");
include!("local_static.rs");
include!("funclets.rs");

/// Parse and validate scalar Clang assembly. Reject unsupported constructs before emission.
pub fn parse(input: &str) -> Parsed<Module> {
    parse_with_guest_globals(input, &[])
}

/// Explicitly give the guest exclusive ownership of named, externally
/// visible writable definitions. Declarations still require a linked definition.
pub fn parse_with_guest_globals(input: &str, symbols: &[&str]) -> Parsed<Module> {
    if symbols.len() > 1024 {
        return Err("too many guest globals".into());
    }
    let mut guest = std::collections::BTreeSet::new();
    for &name in symbols {
        if name.is_empty() || !guest.insert(name) {
            return Err("empty or duplicate guest global".into());
        }
    }
    if input.len() > 8 * 1024 * 1024 {
        return Err("module too large".into());
    }
    if input.contains('\x01') {
        return Err("reserved internal opcode".into());
    }
    let initialized = local_static(input)?;
    let class_input = class_tables(&initialized)?;
    let input = class_input.as_ref();
    let normalized = if input.contains("@__CxxFrameHandler3")
        && input.lines().any(|line| {
            strip_comment(line)
                .trim()
                .ends_with("personality ptr @__CxxFrameHandler3 {")
        }) {
        std::borrow::Cow::Owned(msvc_edges(input)?)
    } else if (input.contains("@__gxx_personality_v0") || input.contains("@__cxa_throw("))
        && input.lines().any(|line| {
            let s = strip_comment(line).trim();
            (s.starts_with("define ") && s.ends_with("personality ptr @__gxx_personality_v0 {"))
                || s.starts_with("declare void @__cxa_throw(")
                || s.contains("call void @__cxa_throw(") && !s.contains('"')
        })
    {
        std::borrow::Cow::Owned(exception_edges(input)?)
    } else {
        normal_edges(input)?
    };
    let input = normalized.as_ref();
    let mut bodies = Vec::new();
    let mut current = None;
    let mut lines = Vec::new();
    let mut instructions = 0;
    let mut struct_layout = None;
    let mut lp64 = true;
    let mut sysv = None;
    let mut linux_gnu = false;
    let mut flat_layout = false;
    let mut uses_spaces = false;
    let mut type_lines = Vec::new();
    let mut global_lines = Vec::new();
    let mut globals = Vec::new();
    let mut global_ids = BTreeMap::new();
    let mut budget: usize = 1024 * 1024;
    for (idx, raw) in input.lines().enumerate() {
        let n = idx + 1;
        if raw.len() > 65536 {
            return Err(format!("line {n}: line too long"));
        }
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        // Ignore comments, quoted byte strings, paths and metadata. Keep the
        // gate independent of where the target lines occur in the module.
        if !uses_spaces
            && (line.contains("addrspace") || line.contains("ptrtoaddr"))
            && !line.starts_with('!')
        {
            uses_spaces = line
                .split('"')
                .step_by(2)
                .flat_map(|part| {
                    part.split(|ch: char| ch.is_whitespace() || ",()[]=:{}".contains(ch))
                })
                .any(|token| matches!(token, "addrspace" | "ptrtoaddr"));
        }
        if line == "}" {
            let sig = current
                .take()
                .ok_or_else(|| format!("line {n}: unexpected closing brace"))?;
            bodies.push(collect(sig, &lines)?);
            lines.clear();
        } else if current.is_some() {
            instructions += 1;
            if instructions > MODULE_LINES || lines.len() >= FUNCTION_LINES {
                return Err("too many instructions".into());
            }
            let s = line.split(", !").next().unwrap_or_default().trim_end();
            lines.push((n, s));
        } else if line.starts_with('$') {
            // Selection has already happened. Accept only named any groups.
            if !line
                .strip_suffix(" = comdat any")
                .and_then(|s| s.strip_prefix('$'))
                .is_some_and(valid_name)
            {
                return Err(format!("line {n}: unsupported comdat"));
            }
        } else if line.starts_with('@') {
            if global_lines.len() >= 1024 {
                return Err(format!("line {n}: too many globals"));
            }
            global_lines.push((n, line));
        } else if line.starts_with('%') {
            if type_lines.len() >= 1024 {
                return Err(format!("line {n}: too many named structs"));
            }
            type_lines.push((n, line));
        } else if line.starts_with("define ") {
            if bodies.len() >= 1024 {
                return Err("too many functions".into());
            }
            current = Some(header(line).map_err(|s| format!("line {n}: {s}"))?);
        } else if line.starts_with("target triple ") {
            let triple = line.split('"').nth(1).ok_or("invalid target triple")?;
            linux_gnu = triple.ends_with("-linux-gnu");
            if sysv
                .replace(triple.starts_with("x86_64-") && triple.split('-').any(|p| p == "linux"))
                .is_some()
            {
                return Err("duplicate target triple".into());
            }
            // Only infer LP64 for a small set of conventional 64-bit Unix targets.
            // A 64-bit pointer alone does not distinguish LP64 from LLP64.
            lp64 &= matches!(
                triple.split('-').next(),
                Some("x86_64" | "aarch64" | "arm64" | "riscv64" | "powerpc64le" | "loongarch64")
            ) && ["linux", "darwin", "macos", "freebsd", "netbsd", "openbsd"]
                .iter()
                .any(|os| triple.split('-').any(|part| part.starts_with(os)))
                && !["ilp32", "x32", "windows", "mingw"]
                    .iter()
                    .any(|abi| triple.contains(abi));
        } else if line.starts_with("target datalayout") {
            let layout = line.split('"').nth(1).ok_or("invalid target layout")?;
            flat_layout = flat_address_layout(layout);
            if struct_layout
                .replace(StructLayout::from_layout(layout))
                .is_some()
            {
                return Err("duplicate target data layout".into());
            }
            if !layout.starts_with("e-")
                || layout.split('-').any(|f| {
                    (f.starts_with("p:") || f.starts_with("p0:"))
                        && f.split(':').nth(1) != Some("64")
                })
            {
                return Err("requires little-endian 64-bit layout".into());
            }
        } else if !["source_filename ", "attributes ", "declare ", "!"]
            .iter()
            .any(|p| line.starts_with(p))
        {
            return Err(format!("line {n}: unsupported module item"));
        }
    }
    if current.is_some() || bodies.is_empty() {
        return Err("missing or incomplete function".into());
    }
    // Read definitions after the module header pass so every type uses the same
    // DataLayout. Resolve named fields after indexing all type names.
    let layout = struct_layout.unwrap_or(StructLayout {
        natural: true,
        i64_natural: true,
        default_vectors: true,
    });
    let mut records = Records {
        layout,
        explicit_layout: struct_layout.is_some(),
        pending: BTreeMap::new(),
        resolved: BTreeMap::new(),
    };
    for (line, source) in type_lines {
        let mut c = Cursor(source);
        let name = (|| -> Parsed<&str> {
            let name = c.record_name()?;
            c.expect("=")?;
            c.expect("type")?;
            Ok(name)
        })()
        .map_err(|e| format!("line {line}: named struct: {e}"))?;
        if records.pending.insert(name, (line, c)).is_some() {
            return Err(format!("line {line}: duplicate named struct"));
        }
    }
    while let Some(&name) = records.pending.keys().next() {
        records.resolve(name, 1)?;
    }
    let types = records.resolved;
    let original_functions = bodies.len();
    if lp64 {
        link_libc(input, &mut bodies, linux_gnu && sysv == Some(true))?;
    }
    let code: CodeIndex<'_, '_> = bodies
        .iter()
        .enumerate()
        .map(|(id, body)| (body.sig.name, (id, &body.labels)))
        .collect();
    let mut writable = Vec::new();
    // Index immutable and writable allocations separately in declaration
    // order, so forward references materialize the same IDs as later loads.
    let mut tables = BTreeMap::new();
    let mut initializers = Vec::new();
    let mut counts = [0usize; 2];
    for (n, line) in global_lines {
        let (name, c, mutable) =
            global_header(line, &mut guest).map_err(|e| format!("line {n}: global: {e}"))?;
        if tables.contains_key(name) || global_ids.contains_key(name) {
            return Err(format!("line {n}: duplicate global"));
        }
        if let Some(entries) =
            relative_targets(line, name, c).map_err(|e| format!("line {n}: global: {e}"))?
        {
            budget = budget
                .checked_sub(entries.len() * 4)
                .ok_or("global byte budget exceeded")?;
            tables.insert(name, entries);
            continue;
        }
        let next = &mut counts[usize::from(mutable)];
        let index = *next + if mutable { 0x4000_0000 } else { 0 };
        *next += 1;
        global_ids.insert(name, index);
        initializers.push((n, c, mutable));
    }
    if let Some(name) = guest.first() {
        return Err(format!("missing guest global definition: {name}"));
    }
    let mut relative = RelativeTables::new();
    if !tables.is_empty() {
        relative_declaration(input)?;
        for (name, entries) in tables {
            let mut pointers = Vec::with_capacity(entries.len());
            for target in entries {
                let id = *global_ids
                    .get(target)
                    .ok_or("unknown relative table target")?;
                if id >= counts[0] {
                    return Err("relative target must be read-only".into());
                }
                pointers.push((0x8000_0000u64 + id as u64) << 32);
            }
            relative.insert(name, pointers);
        }
    }
    let env = GlobalInit {
        layout,
        types: &types,
        code: &code,
        symbols: &global_ids,
    };
    for (n, c, mutable) in initializers {
        let data = constant_global(c, budget, &env, mutable)
            .map_err(|e| format!("line {n}: global: {e}"))?;
        budget -= data.len();
        if mutable {
            writable.push(data)
        } else {
            globals.push(data)
        }
    }
    let sysv = sysv == Some(true) && lp64;
    for body in &bodies[original_functions..] {
        install_ctype(
            body.sig.name,
            &mut globals,
            writable.len(),
            &mut budget,
            &mut global_ids,
        )?;
    }
    let number_declarations = variadic::number_declarations(input);
    if uses_spaces && !(sysv && flat_layout) {
        return Err("requires an explicit flat x86-64 Linux address layout".into());
    }
    let mut signatures = BTreeMap::new();
    for (i, body) in bodies.iter().enumerate() {
        if body.sig.variadic
            && (!sysv
                || body.sig.fast
                || body
                    .sig
                    .args
                    .iter()
                    .any(|a| !matches!(a.1, Ty::Int(1 | 8 | 16 | 32 | 64) | Ty::Ptr)))
        {
            return Err("unsupported variadic target or calling convention".into());
        }
        if global_ids.contains_key(body.sig.name) || relative.contains_key(body.sig.name) {
            return Err("global name conflicts with function".into());
        }
        if signatures.insert(body.sig.name, (i, &body.sig)).is_some() {
            return Err("duplicate function".into());
        }
    }
    let mut functions = Vec::new();
    let mut expansion_budget = 65536;
    for body in &bodies {
        let mut defs = vec![None; body.registers.len()];
        for (i, &(_, ty)) in body.sig.args.iter().enumerate() {
            defs[i] = Some((ty, 0, 0));
        }
        functions.push(
            Decoder {
                pair_slot: None,
                byval: BTreeMap::new(),
                lowered_prefix: Vec::new(),
                expansion_budget: &mut expansion_budget,
                records: BTreeMap::new(),
                vectors: BTreeMap::new(),
                wide: BTreeMap::new(),
                vector_phis: BTreeMap::new(),
                field_base: None,
                lp64,
                sysv,
                va_frame: None,
                code: &code,
                globals: &global_ids,
                relative: &relative,
                constants: &globals,
                number_declarations: &number_declarations,
                layout,
                types: &types,
                body,
                signatures: &signatures,
                defs,
                uses: Vec::new(),
                block: 0,
                pos: 0,
                line: 0,
            }
            .decode()?,
        );
    }
    Ok(Module {
        globals,
        writable,
        functions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalar_float_globals_preserve_bits() {
        let m = parse(
            "@a = private constant float -0.0, align 4
@b = internal global double 0x7FF8000000000042, align 8
@c = private constant float zeroinitializer
@d = internal constant double 0.0
define i64 @probe() {
  %v = load i64, ptr @b
  ret i64 %v
}",
        )
        .unwrap();
        assert_eq!(m.globals[0], (-0.0f32).to_le_bytes());
        assert_eq!(m.writable[0], 0x7ff8_0000_0000_0042u64.to_le_bytes());
        assert_eq!(m.globals[1], [0; 4]);
        assert_eq!(m.globals[2], [0; 8]);
    }

    #[test]
    fn preserve_global_bytes_and_distinguish_trailing_metadata() {
        let m = parse(
            r#"
@a = private unnamed_addr constant [7 x i8] c";, !\22\\\00", align 1, !dbg !42 ; comment
@b = internal local_unnamed_addr constant [2 x i16] [i16 -2, i16 291], align 2
@c = private constant [2 x i64] zeroinitializer
define ptr @get() {
  ret ptr @b
}
"#,
        )
        .unwrap();
        assert_eq!(m.globals[0], b";, !\"\\\0");
        assert_eq!(m.globals[1], [0xfe, 0xff, 0x23, 1]);
        assert_eq!(m.globals[2], [0; 16]);
        assert!(matches!(
            m.functions[0].blocks[0][0],
            Inst::Ret(Some(Val::Imm(0x8000_0001_0000_0000)))
        ));
    }

    #[test]
    fn reject_malformed_or_external_globals() {
        for declaration in [
            "global [1 x i8] [i8 1]",
            "internal global [1 x i8] [i8 1, i8 2]",
            "external constant [1 x i8]",
            "private constant i32 undef",
            "private constant [2 x i8] [i8 3]",
            "private constant [1 x i8] [i8 3, i8 4]",
            "private constant [1 x i8] [i16 3]",
            "private constant [1 x i8] [i8 256]",
            "private constant [1 x i8] [i8 -129]",
            "private constant [1 x i7] [i7 1]",
            "private constant [1 x ptr] [ptr @unknown]",
            "dso_local global i8 7",
            "private constant [1 x [2 x i8]] [[1 x i16] [i16 0]]",
            "private constant [1 x [0 x i8]] zeroinitializer",
            "private constant [2 x [18446744073709551615 x i32]] zeroinitializer",
            "private constant [1 x i32] zeroinitializer, align 3",
            "private constant [1 x i32] zeroinitializer, align 1, align 4",
            "private constant [1 x i8] zeroinitializer, !dbg !oops",
            "private constant [1 x i8] zeroinitializer, !dbg !3 extra",
            r#"private constant [1 x i8] c";"#,
            r#"private constant [1 x i8] c"\0""#,
            r#"private constant [1 x i8] c"\0G""#,
            r#"private constant [1 x i8] c"aa""#,
            r#"private constant [1 x i8] c"""#,
            r#"private constant [1 x i8] c";" garbage"#,
            r#"private constant [1 x i16] c"AA""#,
        ] {
            let ir = format!("@g = {declaration}\ndefine void @f() {{\nret void\n}}");
            assert!(
                parse(&ir).unwrap_err().starts_with("line 1: global:"),
                "{declaration}"
            );
        }
    }

    #[test]
    fn global_symbols_and_decoded_size_are_bounded() {
        let one = "@x = private constant [1 x i8] zeroinitializer\n";
        let max = "@big = private constant [131072 x i64] zeroinitializer\n";
        let body = "define void @f() {\nret void\n}";
        assert!(parse(&format!("{max}{body}")).is_ok());
        assert!(
            parse(&format!("{one}{max}{body}"))
                .unwrap_err()
                .contains("budget")
        );
        assert!(
            parse(&format!("{one}{one}{body}"))
                .unwrap_err()
                .contains("duplicate global")
        );
        assert!(
            parse(&format!("{}{body}", one.replace("@x", "@f")))
                .unwrap_err()
                .contains("conflicts")
        );
        assert!(
            parse("define ptr @f() {\nret ptr @missing\n}")
                .unwrap_err()
                .contains("unknown global")
        );
        let mut declarations = String::new();
        for i in 0..1024 {
            declarations.push_str(&one.replace("@x", &format!("@g{i}")));
        }
        assert!(parse(&format!("{declarations}{body}")).is_ok());
        assert!(
            parse(&format!("{declarations}{one}{body}"))
                .unwrap_err()
                .contains("too many globals")
        );
        assert!(
            parse(&format!(
                "@g = private constant [{} x i64] zeroinitializer\n{body}",
                usize::MAX
            ))
            .unwrap_err()
            .contains("budget")
        );
    }

    #[test]
    fn implicit_entry_and_forward_reference() {
        let m = parse(
            "define i32 @sum(i32 noundef %0) {
            br label %2
            2:
            %3 = phi i32 [ 0, %1 ], [ %4, %2 ]
            %4 = add nsw i32 %3, 1
            %5 = icmp eq i32 %4, %0
            br i1 %5, label %6, label %2, !llvm.loop !4
            6:
            ret i32 %4
        }",
        )
        .unwrap();
        assert_eq!(m.functions[0].regs, 4);
        assert_eq!(m.functions[0].blocks.len(), 3);
    }

    #[test]
    fn rejects_invalid_cfg_and_ssa() {
        for body in [
            "br label %unknown",
            "ret i32 %missing",
            "ret i32 %a\n%a = add i32 1, 2",
            "%a = add i32 %a, 1\nret i32 %a",
            "%a = sub i8 1, 2\nret i32 %a",
            "%a = add i32 1, 2\n%a = sub i32 1, 2\nret i32 %a",
            "br label %b\nb:\n%a = phi i32 [ 0, %b ]\nret i32 %a",
            "br i1 true, label %b, label %c\nb:\n%a = sub i32 2, 1\nbr label %c\nc:\nret i32 %a",
            "ret i32 poison",
            "ret i32 4294967296",
            "ret i32 0\nret i32 1",
            "%p = alloca i32\nret i32 %p",
            "%v = call i32 @missing()\nret i32 %v",
            "%v = call i32 @f(i32 0)\nret i32 %v",
            "%v = load volatile i32, ptr null\nret i32 %v",
            "ret i32 0 trailing",
        ] {
            assert!(
                parse(&format!("define i32 @f() {{\n{body}\n}}")).is_err(),
                "{body}"
            );
        }
    }

    #[test]
    fn switch_rewrites_repeated_phi_predecessors() {
        let source = "define i32 @f(i32 %x) {
            entry:
            switch i32 %x, label %join [
              i32 1, label %join
              i32 2, label %other
              i32 3, label %join
            ]
            other:
            br label %join
            join:
            %a = phi i32 [ 5, %entry ], [ 5, %entry ], [ 5, %entry ], [ 3, %other ]
            ret i32 %a
        }";
        let m = parse(source).unwrap();
        for (x, expected) in [(0, 5), (1, 5), (2, 3), (3, 5), (4, 5)] {
            assert_eq!(crate::interpreter::run(&m, "f", &[x], 100), Ok(expected));
        }
        assert!(parse(&source.replace("i32 3,", "i32 1,")).is_err());
        assert!(parse(&source.replacen("5,", "6,", 1)).is_err());
    }

    #[test]
    fn unary_flags_widths_and_host_shims() {
        for (signature, arg, expected) in [
            ("i32 @abs(i32 %x)", 0xffff_fffe, 2),
            ("i64 @labs(i64 %x)", u64::MAX, 1),
            ("i64 @llabs(i64 %x)", 42, 42),
            ("i8 @llvm.abs.i8(i8 %x, i1 false)", 128, 128),
            ("i24 @llvm.ctlz.i24(i24 %x, i1 false)", 0, 24),
            ("i5 @llvm.cttz.i5(i5 %x, i1 true)", 8, 3),
            ("i7 @llvm.ctpop.i7(i7 %x)", 127, 7),
            ("i4 @llvm.bitreverse.i4(i4 %x)", 11, 13),
            (
                "i48 @llvm.bswap.i48(i48 %x)",
                0x010203040506,
                0x060504030201,
            ),
        ] {
            let ty = signature.split_whitespace().next().unwrap();
            let source =
                format!("define {ty} @f({ty} %x) {{\n %r = call {signature}\n ret {ty} %r\n}}");
            let m = parse(&source).unwrap();
            assert_eq!(crate::interpreter::run(&m, "f", &[arg], 100), Ok(expected));
        }
        let m = parse("define i32 @f() {\n %r = call i32 @abs(i32 -2147483648)\n ret i32 %r\n}")
            .unwrap();
        assert!(crate::interpreter::run(&m, "f", &[], 100).is_err());
        assert!(
            parse("define i8 @f() {\n %r = call i8 @llvm.bswap.i8(i8 1)\n ret i8 %r\n}").is_err()
        );
    }

    #[test]
    fn validates_lifetime_marker_operands() {
        let src = "define void @f() {\n %x = alloca i32\n call void @llvm.lifetime.start.p0(i64 4, ptr nonnull %x) #3\n call void @llvm.lifetime.end.p0(ptr %x)\n ret void\n}";
        assert!(parse(src).is_ok());
        assert!(parse(&src.replace("ptr %x", "ptr %y")).is_err());
        assert!(parse(&src.replace("i64 4", "i32 4")).is_err());
    }

    #[test]
    fn external_heap_calls_use_lp64_signatures() {
        let source = r#"
target triple = "x86_64-pc-linux-gnu"
define void @allocations(i64 %n) {
    %a = tail call noalias dereferenceable_or_null(16416) ptr @malloc(i64 noundef 16416) #9
    %b = call noalias ptr @calloc(i64 noundef %n, i64 noundef 4)
    %c = call ptr @realloc(ptr allocptr nocapture noundef %b, i64 %n)
    tail call void @free(ptr noundef nonnull %a) #18
    call ccc void @free(ptr null)
    call void @free(ptr %c)
    ret void
}
"#;
        let module = parse(source).unwrap();
        let b = &module.functions[0].blocks[0];
        assert!(matches!(b[0], Inst::Malloc(1, Val::Imm(16416))));
        assert!(matches!(b[1], Inst::Calloc(2, Val::Reg(0), Val::Imm(4))));
        assert!(matches!(b[2], Inst::Realloc(3, Val::Reg(2), Val::Reg(0))));
        assert!(matches!(b[3], Inst::Free(Val::Reg(1))));
        assert!(matches!(b[4], Inst::Free(Val::Imm(0))));
        for triple in [
            "x86_64-pc-windows-msvc",
            "i686-pc-linux-gnu",
            "x86_64-linux-gnux32",
            "aarch64-linux-gnu_ilp32",
        ] {
            assert!(
                parse(&source.replace("x86_64-pc-linux-gnu", triple))
                    .unwrap_err()
                    .contains("LP64")
            );
        }
    }

    #[test]
    fn prefer_definitions_over_external_heap_calls() {
        for symbol in ["malloc", "calloc", "realloc", "free"] {
            let source = format!(
                "define i32 @probe() {{\n %r = call i32 @{symbol}(i8 2)\n ret i32 %r\n}}\ndefine i32 @{symbol}(i8 %x) {{\nret i32 9\n}}"
            );
            let m = parse(&source).unwrap();
            assert!(matches!(
                m.functions[0].blocks[0][0],
                Inst::Call(Some(0), 1, _)
            ));
        }
    }

    #[test]
    fn reject_malformed_external_heap_calls() {
        for call in [
            "%a = call ptr @malloc(i32 8)",
            "%a = call ptr @malloc(ptr null)",
            "%a = call ptr @malloc(i64 8, i64 9)",
            "%a = call i64 @malloc(i64 8)",
            "%a = call ptr @malloc(i64 8) #bad",
            "%a = call fastcc ptr @malloc(i64 8)",
            "%a = call ptr @calloc(i64 4)",
            "%a = call ptr @calloc(i64 4, i32 4)",
            "%a = call ptr @realloc(i64 0, i64 8)",
            "%a = call ptr @realloc(ptr %n, i64 8)",
            "%a = call ptr @realloc(ptr null, i32 1)",
            "%a = call void @free(ptr null)",
            "call ptr @free(ptr null)",
            "call void @free(i64 0)",
            "call void @free()",
            "call void @free(ptr null, ptr null)",
            "call void @free(ptr null) trailing",
        ] {
            let ir = format!("define void @f(i64 %n) {{\n{call}\nret void\n}}");
            assert!(parse(&ir).unwrap_err().starts_with("line 2:"), "{call}");
        }
    }

    #[test]
    fn memory_intrinsic_signatures() {
        let source = "define void @f(ptr %x, ptr %y){
            call void @llvm.memcpy.p0.p0.i32(ptr align 4 %x, ptr align 4 %y, i32 4, i1 false)
            call void @llvm.memmove.p0.p0.i64(ptr %x, ptr %y, i64 1, i1 false)
            call void @llvm.memset.p0.i64(ptr %x, i8 -1, i64 1, i1 false)
            ret void
        }";
        let m = parse(source).unwrap();
        let b = &m.functions[0].blocks[0];
        assert!(matches!(b[0], Inst::Copy(_, _, Val::Imm(4), false)));
        assert!(matches!(b[1], Inst::Copy(_, _, Val::Imm(1), true)));
        assert!(matches!(b[2], Inst::Fill(_, Val::Imm(255), Val::Imm(1))));
        assert!(parse(&source.replace("false", "true")).is_err());
        assert!(parse(&source.replace("i32 4", "i64 4")).is_err());
    }

    #[test]
    fn fixed_array_and_intrinsic() {
        let m = parse(
            "define i32 @read(i32 %a) {
            %array = alloca [4 x i32], align 16
            %p = getelementptr inbounds [4 x i32], ptr %array, i64 0, i64 3
            store i32 %a, ptr %p, align 4
            %n = load i32, ptr %p, align 4
            %r = tail call i32 @llvm.smax.i32(i32 %n, i32 0)
            ret i32 %r
        }",
        )
        .unwrap();
        let b = &m.functions[0].blocks[0];
        assert!(matches!(b[0], Inst::Alloca(_, 16)));
        assert!(matches!(b[1], Inst::Gep(_, _, 4, 64, Val::Imm(3))));
        assert!(matches!(&b[4],Inst::Bin(_,op,32,_,_) if op=="smax"));
    }
}
