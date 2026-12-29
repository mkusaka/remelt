// Included verbatim in generated Rust. Guest addresses never reach the host as pointers.
const MEMORY_LIMIT: usize = 16 * 1024 * 1024;
const ALLOCATION_LIMIT: usize = 65536;
pub(crate) type Trap<T> = Result<T, &'static str>;

pub(crate) struct Machine {
    fuel: u64,
    next_id: u32,
    stack: Vec<Allocation>,
    live: usize,
}

struct Allocation {
    id: u32,
    bytes: Vec<Option<u8>>,
}

impl Machine {
    pub(crate) fn new(fuel: u64) -> Self {
        Self {
            fuel,
            next_id: 0,
            stack: Vec::new(),
            live: 0,
        }
    }

    pub(crate) fn charge(&mut self, n: u64) -> Trap<()> {
        self.fuel = self.fuel.checked_sub(n).ok_or("out of fuel")?;
        Ok(())
    }

    pub(crate) fn alloc(&mut self, size: u64) -> Trap<u64> {
        let n = usize::try_from(size).map_err(|_| "allocation size")?;
        if n > MEMORY_LIMIT - self.live || self.stack.len() >= ALLOCATION_LIMIT {
            return Err("memory limit");
        }
        self.next_id = self.next_id.checked_add(1).ok_or("allocation id limit")?;
        self.live += n;
        self.stack.push(Allocation {
            id: self.next_id,
            bytes: vec![None; n],
        });
        Ok(u64::from(self.next_id) << 32)
    }

    pub(crate) fn restore(&mut self, mark: usize) {
        for a in self.stack.drain(mark..) {
            self.live -= a.bytes.len();
        }
    }

    fn locate(&self, ptr: u64, n: usize) -> Trap<(usize, std::ops::Range<usize>)> {
        let id = (ptr >> 32) as u32;
        let offset = ptr as u32 as usize;
        let index = self
            .stack
            .binary_search_by_key(&id, |a| a.id)
            .map_err(|_| "invalid allocation")?;
        let end = offset.checked_add(n).ok_or("out of bounds")?;
        if end > self.stack[index].bytes.len() {
            return Err("out of bounds");
        }
        Ok((index, offset..end))
    }

    pub(crate) fn access(&mut self, ptr: u64, n: usize) -> Trap<&mut [Option<u8>]> {
        let (index, range) = self.locate(ptr, n)?;
        Ok(&mut self.stack[index].bytes[range])
    }

    pub(crate) fn fill(&mut self, dest: u64, byte: u64, count: u64) -> Trap<()> {
        if count == 0 {
            return Ok(());
        }
        self.charge(count)?;
        let n = usize::try_from(count).map_err(|_| "out of bounds")?;
        self.access(dest, n)?.fill(Some(byte as u8));
        Ok(())
    }

    pub(crate) fn copy(&mut self, dest: u64, src: u64, count: u64, is_move: bool) -> Trap<()> {
        if count == 0 {
            return Ok(());
        }
        self.charge(count)?;
        let n = usize::try_from(count).map_err(|_| "out of bounds")?;
        let (d, dst) = self.locate(dest, n)?;
        let (s, source) = self.locate(src, n)?;
        if d == s {
            // LLVM memcpy allows equal pointers. Only memmove allows partial overlap.
            if !is_move && dst.start != source.start && dst.start.abs_diff(source.start) < n {
                return Err("overlapping memcpy");
            }
            self.stack[d].bytes.copy_within(source, dst.start);
        } else {
            let (to, from) = if d < s {
                let (left, right) = self.stack.split_at_mut(s);
                (&mut left[d], &right[0])
            } else {
                let (left, right) = self.stack.split_at_mut(d);
                (&mut right[0], &left[s])
            };
            to.bytes[dst].copy_from_slice(&from.bytes[source]);
        }
        Ok(())
    }
}

impl Machine {
    pub(crate) fn mark(&self) -> usize {
        self.stack.len()
    }

    pub(crate) fn load(&mut self, ptr: u64, width: u32) -> Trap<u64> {
        let mut buf = [0; 8];
        for (out, byte) in buf
            .iter_mut()
            .zip(self.access(ptr, width.div_ceil(8) as usize)?)
        {
            *out = byte.ok_or("uninitialized byte")?;
        }
        Ok(u64::from_le_bytes(buf) & mask(width))
    }

    pub(crate) fn store(&mut self, ptr: u64, width: u32, value: u64) -> Trap<()> {
        for (out, byte) in self
            .access(ptr, width.div_ceil(8) as usize)?
            .iter_mut()
            .zip((value & mask(width)).to_le_bytes())
        {
            *out = Some(byte);
        }
        Ok(())
    }
}

pub(crate) fn mask(w: u32) -> u64 {
    u64::MAX.checked_shr(64u32.saturating_sub(w)).unwrap_or(0)
}

pub(crate) fn signed(v: u64, w: u32) -> i64 {
    let shift = 64 - w.clamp(1, 64);
    ((v << shift) as i64) >> shift
}

pub(crate) fn gep(ptr: u64, stride: usize, width: u32, index: u64) -> Trap<u64> {
    let delta = i128::from(signed(index, width)) * stride as i128;
    let offset = u32::try_from(i128::from(ptr as u32) + delta).map_err(|_| "offset overflow")?;
    Ok(pack(ptr, offset))
}

// The Verus harness extracts this function's expression directly.
fn pack(ptr: u64, offset: u32) -> u64 {
    (ptr & 0xffff_ffff_0000_0000u64) | (offset as u64)
}

pub(crate) fn bin(op: &str, w: u32, a: u64, b: u64) -> Trap<u64> {
    let m = mask(w);
    let (a, b) = (a & m, b & m);
    let v = match op {
        "add" => a.wrapping_add(b),
        "sub" => a.wrapping_sub(b),
        "mul" => a.wrapping_mul(b),
        "and" => a & b,
        "or" => a | b,
        "xor" => a ^ b,
        "smin" => signed(a, w).min(signed(b, w)) as u64,
        "smax" => signed(a, w).max(signed(b, w)) as u64,
        "umin" => a.min(b),
        "umax" => a.max(b),
        "udiv" => a.checked_div(b).ok_or("division by zero")?,
        "urem" => a.checked_rem(b).ok_or("division by zero")?,
        "sdiv" | "srem" => {
            let (x, y) = (signed(a, w), signed(b, w));
            if y == 0 || (x == signed(!(m >> 1), w) && y == -1) {
                return Err("invalid signed division");
            }
            if op == "sdiv" {
                (x / y) as u64
            } else {
                (x % y) as u64
            }
        }
        "shl" | "lshr" | "ashr" if b >= u64::from(w.min(64)) => return Err("invalid shift"),
        "shl" => a << b,
        "lshr" => a >> b,
        "ashr" => (signed(a, w) >> b) as u64,
        _ => return Err("invalid binary op"),
    };
    Ok(v & m)
}

pub(crate) fn cmp(op: &str, w: u32, a: u64, b: u64) -> Trap<u64> {
    let (a, b) = (a & mask(w), b & mask(w));
    Ok(u64::from(match op {
        "eq" => a == b,
        "ne" => a != b,
        "ult" => a < b,
        "ule" => a <= b,
        "ugt" => a > b,
        "uge" => a >= b,
        "slt" => signed(a, w) < signed(b, w),
        "sle" => signed(a, w) <= signed(b, w),
        "sgt" => signed(a, w) > signed(b, w),
        "sge" => signed(a, w) >= signed(b, w),
        _ => return Err("invalid predicate"),
    }))
}

pub(crate) fn cast(op: &str, w: u32, a: u64, out: u32) -> Trap<u64> {
    let v = match op {
        "sext" => signed(a, w) as u64,
        "zext" | "trunc" => a & mask(w),
        _ => return Err("invalid cast"),
    };
    Ok(v & mask(out))
}

pub(crate) fn unary(op: &str, w: u32, value: u64) -> Trap<u64> {
    if !(1..=64).contains(&w) {
        return Err("invalid integer width");
    }
    let value = value & mask(w);
    match op {
        "c_abs" if value == 1u64 << (w - 1) => Err("absolute value overflow"),
        "abs" | "c_abs" => Ok(signed(value, w).unsigned_abs()),
        "ctpop" => Ok(u64::from(value.count_ones())),
        "ctlz" => Ok(u64::from(value.leading_zeros() - (64 - w))),
        "cttz" => Ok(u64::from(value.trailing_zeros().min(w))),
        "bswap" if matches!(w, 16 | 32 | 48 | 64) => Ok(value.swap_bytes() >> (64 - w)),
        "bitreverse" => Ok(value.reverse_bits() >> (64 - w)),
        _ => Err("unsupported unary operation"),
    }
}
