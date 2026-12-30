// Included verbatim in generated Rust. Guest addresses never reach the host as pointers.
const MEMORY_LIMIT: usize = 16 * 1024 * 1024;
const ALLOCATION_LIMIT: usize = 65536;
// Lower allocation IDs belong to dynamic storage. Globals are partitioned,
// dense in declaration order and independent of stack marks and host buffers.
const GLOBAL_BASE: u32 = 0x8000_0000;
pub(crate) type Trap<T> = Result<T, &'static str>;

pub(crate) struct Machine {
    installed: bool,
    pub(crate) exception: Option<u64>,
    fuel: u64,
    next_id: u32,
    // Shared dense storage lets copy borrow disjoint regions without scratch
    // space. Only the sorted frame index participates in mark and restore.
    storage: Vec<Allocation>,
    stack: Vec<(u32, usize)>,
    heap: std::collections::BTreeMap<u32, usize>,
    globals: Vec<Box<[u8]>>,
    live: usize,
}

struct Allocation {
    id: u32,
    exception_tag: u8,
    bytes: Cells,
}

// Host imports and writable globals start dense. Mutable access to optional
// cells converts it once, preserving all bytes and the allocation identity.
enum Cells {
    Dense(Vec<u8>),
    Tracked(Vec<Option<u8>>),
}

impl Cells {
    fn len(&self) -> usize {
        match self {
            Self::Dense(b) => b.len(),
            Self::Tracked(b) => b.len(),
        }
    }

    fn tracked(&mut self) -> Trap<&mut Vec<Option<u8>>> {
        if let Self::Dense(b) = self {
            *self = Self::Tracked(b.iter().copied().map(Some).collect());
        }
        match self {
            Self::Tracked(b) => Ok(b),
            Self::Dense(_) => Err("invalid allocation"),
        }
    }

    fn write(&mut self, range: std::ops::Range<usize>, input: &[u8]) {
        match self {
            Self::Dense(b) => b[range].copy_from_slice(input),
            Self::Tracked(b) => {
                for (slot, &byte) in b[range].iter_mut().zip(input) {
                    *slot = Some(byte);
                }
            }
        }
    }
}

impl Machine {
    pub(crate) fn new(fuel: u64) -> Self {
        Self {
            installed: false,
            exception: None,
            fuel,
            next_id: 0,
            storage: Vec::new(),
            stack: Vec::new(),
            heap: std::collections::BTreeMap::new(),
            globals: Vec::new(),
            live: 0,
        }
    }

    pub(crate) fn refuel(&mut self, fuel: u64) {
        self.fuel = fuel;
    }
    pub(crate) fn first_entry(&mut self) -> bool {
        !std::mem::replace(&mut self.installed, true)
    }

    pub(crate) fn charge(&mut self, n: u64) -> Trap<()> {
        self.fuel = self.fuel.checked_sub(n).ok_or("out of fuel")?;
        Ok(())
    }

    fn check_allocation(&self, n: usize) -> Trap<()> {
        if n > MEMORY_LIMIT - self.live
            || self.storage.len() + self.globals.len() >= ALLOCATION_LIMIT
        {
            return Err("memory limit");
        }
        Ok(())
    }

    pub(crate) fn install_global(&mut self, bytes: &[u8]) -> Trap<()> {
        self.check_allocation(bytes.len())?;
        self.charge(bytes.len() as u64)?;
        self.globals.push(Box::from(bytes));
        self.live += bytes.len();
        Ok(())
    }

    fn global_slice(globals: &[Box<[u8]>], ptr: u64, n: usize) -> Trap<&[u8]> {
        let id = (ptr >> 32) as u32;
        let index = id.checked_sub(GLOBAL_BASE).ok_or("invalid allocation")?;
        let bytes = globals.get(index as usize).ok_or("invalid allocation")?;
        let offset = ptr as u32 as usize;
        bytes
            .get(offset..)
            .and_then(|tail| tail.get(..n))
            .ok_or("out of bounds")
    }

    fn new_id(&self) -> Trap<u32> {
        if self.next_id >= GLOBAL_BASE - 1 {
            return Err("allocation id limit");
        }
        Ok(self.next_id + 1)
    }

    fn allocate(
        &mut self,
        size: u64,
        heap: bool,
        initialize: impl FnOnce(usize) -> Cells,
    ) -> Trap<u64> {
        let n = usize::try_from(size).map_err(|_| "allocation size")?;
        self.check_allocation(n)?;
        let id = self.new_id()?;
        if heap {
            self.charge(size)?;
        }
        self.next_id = id;
        self.live += n;
        let index = self.storage.len();
        if heap {
            self.heap.insert(id, index);
        } else {
            self.stack.push((id, index));
        }
        self.storage.push(Allocation {
            id,
            exception_tag: 0,
            bytes: initialize(n),
        });
        Ok(u64::from(id) << 32)
    }

    pub(crate) fn alloc(&mut self, size: u64) -> Trap<u64> {
        self.allocate(size, false, |n| Cells::Tracked(vec![None; n]))
    }

    // Construct the initialized cells once, after the normal size and ID
    // checks. The host slice is never exposed to guest execution.
    pub(crate) fn alloc_buffer(&mut self, input: &[u8]) -> Trap<u64> {
        self.allocate(input.len() as u64, false, |_| Cells::Dense(input.to_vec()))
    }

    pub(crate) fn heap_alloc(&mut self, size: u64, zero: bool) -> Trap<u64> {
        self.allocate(size, true, |n| Cells::Tracked(vec![zero.then_some(0); n]))
    }

    pub(crate) fn tag_exception(&mut self, ptr: u64, tag: u8, bytes: u8) -> Trap<()> {
        let index = self.heap_index(ptr)?;
        let object = &mut self.storage[index];
        if !(1..=15).contains(&tag)
            || object.exception_tag != 0
            || object.bytes.len() != usize::from(bytes)
        {
            return Err("invalid exception payload");
        }
        object.exception_tag = tag;
        Ok(())
    }

    pub(crate) fn enter_pad(
        &mut self,
        mask: u16,
        fallback: Option<u8>,
    ) -> Trap<Option<(u64, u64)>> {
        let ptr = self.exception.ok_or("missing exception")?;
        let tag = self.storage[self.heap_index(ptr)?].exception_tag;
        if tag == 0 {
            return Err("untagged exception payload");
        }
        let selector = if mask & (1u16 << tag) != 0 {
            tag
        } else if let Some(other) = fallback {
            other
        } else {
            // A nonmatching catch-only frame cannot consume the object.
            return Ok(None);
        };
        self.exception = None;
        Ok(Some((ptr, u64::from(selector))))
    }

    fn heap_index(&self, ptr: u64) -> Trap<usize> {
        if ptr as u32 != 0 || ptr >> 63 != 0 {
            return Err("interior heap pointer");
        }
        self.heap
            .get(&((ptr >> 32) as u32))
            .copied()
            .ok_or("invalid heap pointer")
    }

    // The exception object stays allocated until end_catch. Only
    // the pointer type needs adjustment for a by-value handler.
    pub(crate) fn catch_value(&mut self, ptr: u64) -> Trap<u64> {
        let index = self.heap_index(ptr)?;
        match self.storage[index].exception_tag {
            1..=14 => Ok(ptr),
            15 => self.load(ptr, 64),
            _ => Err("invalid catch object"),
        }
    }

    // The caller removes the old ID from its index first. If the last slot
    // moves, repair its one remaining index without changing its guest ID.
    fn release(&mut self, index: usize) {
        let old = self.storage.swap_remove(index);
        self.live -= old.bytes.len();
        if let Some(moved) = self.storage.get(index) {
            if let Ok(i) = self.stack.binary_search_by_key(&moved.id, |item| item.0) {
                self.stack[i].1 = index;
            } else {
                self.heap.insert(moved.id, index);
            }
        }
    }

    pub(crate) fn restore(&mut self, mark: usize) {
        for _ in mark..self.stack.len() {
            if let Some((_, index)) = self.stack.pop() {
                self.release(index);
            }
        }
    }

    pub(crate) fn heap_free(&mut self, ptr: u64) -> Trap<()> {
        if ptr == 0 {
            return Ok(());
        }
        let index = self.heap_index(ptr)?;
        self.heap.remove(&self.storage[index].id);
        self.release(index);
        Ok(())
    }

    pub(crate) fn heap_resize(&mut self, ptr: u64, size: u64) -> Trap<u64> {
        if ptr == 0 {
            return self.heap_alloc(size, false);
        }
        if size == 0 {
            self.heap_free(ptr)?;
            return Ok(0);
        }
        let index = self.heap_index(ptr)?;
        let n = usize::try_from(size).map_err(|_| "allocation size")?;
        let old = self.storage[index].bytes.len();
        let others = self.live - old;
        if n > MEMORY_LIMIT - others {
            return Err("memory limit");
        }
        let id = self.new_id()?;
        self.charge(size)?;
        // All guest-visible checks precede invalidation of the old ID.
        let a = &mut self.storage[index];
        let bytes = a.bytes.tracked()?;
        self.heap.remove(&a.id);
        self.next_id = id;
        a.id = id;
        a.exception_tag = 0;
        bytes.resize(n, None);
        bytes.shrink_to_fit();
        self.live = others + n;
        self.heap.insert(id, index);
        Ok(u64::from(id) << 32)
    }

    // Keep the stack search and heap map out of the common dense path.
    // Compacted or sparse storage still resolves through the original maps.
    #[inline(never)]
    fn lookup_slot(&self, id: u32) -> Trap<usize> {
        match self.stack.binary_search_by_key(&id, |item| item.0) {
            Ok(i) => Ok(self.stack[i].1),
            Err(_) => self.heap.get(&id).copied().ok_or("invalid allocation"),
        }
    }

    #[inline(always)]
    fn locate(&self, ptr: u64, n: usize) -> Trap<(usize, std::ops::Range<usize>)> {
        let id = (ptr >> 32) as u32;
        if readonly_id(id) {
            return Err("read-only global");
        }
        let offset = ptr as u32 as usize;
        // In fresh frames, guest IDs often follow the dense storage order.
        // Compaction, resize and writable globals can break that correspondence.
        // A slot is usable only when it still owns this exact allocation ID.
        let index = (id as usize).wrapping_sub(1);
        let index = if index < self.storage.len() && self.storage[index].id == id {
            index
        } else {
            self.lookup_slot(id)?
        };
        let end = offset.checked_add(n).ok_or("out of bounds")?;
        if end > self.storage[index].bytes.len() {
            return Err("out of bounds");
        }
        Ok((index, offset..end))
    }

    pub(crate) fn access(&mut self, ptr: u64, n: usize) -> Trap<&mut [Option<u8>]> {
        let (index, range) = self.locate(ptr, n)?;
        Ok(&mut self.storage[index].bytes.tracked()?[range])
    }

    pub(crate) fn dense_buffer(&self, ptr: u64, n: usize) -> Trap<Option<&[u8]>> {
        let (index, range) = self.locate(ptr, n)?;
        Ok(match &self.storage[index].bytes {
            Cells::Dense(b) => Some(&b[range]),
            Cells::Tracked(_) => None,
        })
    }

    pub(crate) fn fill(&mut self, dest: u64, byte: u64, count: u64) -> Trap<()> {
        if count == 0 {
            return Ok(());
        }
        self.charge(count)?;
        let n = usize::try_from(count).map_err(|_| "out of bounds")?;
        let (index, range) = self.locate(dest, n)?;
        match &mut self.storage[index].bytes {
            Cells::Dense(b) => b[range].fill(byte as u8),
            Cells::Tracked(b) => b[range].fill(Some(byte as u8)),
        }
        Ok(())
    }

    pub(crate) fn copy(&mut self, dest: u64, src: u64, count: u64, is_move: bool) -> Trap<()> {
        if count == 0 {
            return Ok(());
        }
        self.charge(count)?;
        let n = usize::try_from(count).map_err(|_| "out of bounds")?;
        let (d, dst) = self.locate(dest, n)?;
        if readonly_id((src >> 32) as u32) {
            let bytes = Self::global_slice(&self.globals, src, n)?;
            self.storage[d].bytes.write(dst, bytes);
            return Ok(());
        }
        // A successful destination lookup also resolves the source if
        // both pointers carry that same live allocation ID. Validate the
        // independent source window before checking for partial overlap.
        let (s, source) = if dest >> 32 == src >> 32 {
            let offset = src as u32 as usize;
            let end = offset.checked_add(n).ok_or("out of bounds")?;
            if end > self.storage[d].bytes.len() {
                return Err("out of bounds");
            }
            (d, offset..end)
        } else {
            self.locate(src, n)?
        };
        if d == s {
            // LLVM memcpy allows equal pointers. Only memmove allows partial overlap.
            if !is_move && dst.start != source.start && dst.start.abs_diff(source.start) < n {
                return Err("overlapping memcpy");
            }
            match &mut self.storage[d].bytes {
                // Keep one full 128-bit window in a value before the write.
                // A move may overlap the source in either direction.
                Cells::Dense(b) if n == 16 => {
                    let word = *b[source].first_chunk::<16>().ok_or("out of bounds")?;
                    b[dst].copy_from_slice(&word);
                }
                Cells::Dense(b) => b.copy_within(source, dst.start),
                Cells::Tracked(b) => b.copy_within(source, dst.start),
            }
        } else {
            let (to, from) = if d < s {
                let (left, right) = self.storage.split_at_mut(s);
                (&mut left[d], &mut right[0])
            } else {
                let (left, right) = self.storage.split_at_mut(d);
                (&mut right[0], &mut left[s])
            };
            // A complete, initialized stack or heap object can keep both
            // allocations dense. Bound the temporary by the copied length.
            if (9..=256).contains(&n)
                && matches!(to.bytes, Cells::Dense(_))
                && let Cells::Tracked(cells) = &from.bytes
                && n == cells.len()
                && let Some(bytes) = cells.iter().copied().collect::<Option<Vec<_>>>()
            {
                from.bytes = Cells::Dense(bytes);
            }
            match &from.bytes {
                Cells::Dense(b) => to.bytes.write(dst, &b[source]),
                Cells::Tracked(b) => {
                    let input = &b[source];
                    if let Cells::Dense(bytes) = &mut to.bytes {
                        let out = &mut bytes[dst.clone()];
                        match input {
                            [Some(a)] => out[0] = *a,
                            [Some(a), Some(b)] => out.copy_from_slice(&[*a, *b]),
                            [Some(a), Some(b), Some(c), Some(d)] => {
                                out.copy_from_slice(&[*a, *b, *c, *d]);
                            }
                            [
                                Some(a),
                                Some(b),
                                Some(c),
                                Some(d),
                                Some(e),
                                Some(f),
                                Some(g),
                                Some(h),
                            ] => {
                                out.copy_from_slice(&[*a, *b, *c, *d, *e, *f, *g, *h]);
                            }
                            _ => to.bytes.tracked()?[dst].copy_from_slice(input),
                        }
                    } else {
                        to.bytes.tracked()?[dst].copy_from_slice(input);
                    }
                }
            }
        }
        Ok(())
    }
}

impl Machine {
    pub(crate) fn mark(&self) -> usize {
        self.stack.len()
    }

    pub(crate) fn stack_array(&mut self, bytes: u64, count: u64) -> Trap<u64> {
        let size = bytes.checked_mul(count).ok_or("allocation overflow")?;
        self.check_allocation(usize::try_from(size).map_err(|_| "allocation size")?)?;
        self.new_id()?;
        self.charge(size)?;
        self.alloc(size)
    }

    // Pin the boundary to its allocation ID. Recycling a storage slot
    // cannot resurrect an older checkpoint at the same depth. The 31-bit
    // ID and 17-bit depth (0 through 65536) leave a disjoint high tag.
    fn checkpoint(id: u32, depth: usize) -> u64 {
        0x9000_0000_0000_0000 + (u64::from(id) << 17) + depth as u64
    }

    pub(crate) fn stack_save(&self) -> u64 {
        let id = self.stack.last().map_or(0, |item| item.0);
        Self::checkpoint(id, self.mark())
    }

    pub(crate) fn stack_restore(&mut self, token: u64, floor: usize) -> Trap<()> {
        let depth = (token & 0x1ffff) as usize;
        if depth < floor || depth > self.mark() {
            return Err("invalid stack checkpoint");
        }
        let id = self.stack[..depth].last().map_or(0, |item| item.0);
        if token != Self::checkpoint(id, depth) {
            return Err("invalid stack checkpoint");
        }
        self.restore(depth);
        Ok(())
    }

    pub(crate) fn load(&mut self, ptr: u64, width: u32) -> Trap<u64> {
        let mut buf = [0; 8];
        if readonly_id((ptr >> 32) as u32) {
            let n = width.div_ceil(8) as usize;
            let source = Self::global_slice(&self.globals, ptr, n)?;
            buf.get_mut(..n)
                .ok_or("invalid load width")?
                .copy_from_slice(source);
            return Ok(u64::from_le_bytes(buf) & mask(width));
        }
        // Resolve the complete range before testing any initialization bit.
        // Fixed-width arms expose the byte order to the optimizer without
        // alignment assumptions. Partial-width loads keep the final mask.
        let (index, range) = self.locate(ptr, width.div_ceil(8) as usize)?;
        let bytes = match &self.storage[index].bytes {
            Cells::Dense(b) => {
                let word = match b[range] {
                    [a] => u64::from(a),
                    [a, b] => u64::from(u16::from_le_bytes([a, b])),
                    [a, b, c, d] => u64::from(u32::from_le_bytes([a, b, c, d])),
                    [a, b, c, d, e, f, g, h] => u64::from_le_bytes([a, b, c, d, e, f, g, h]),
                    ref bytes => {
                        let n = bytes.len().min(8);
                        buf[..n].copy_from_slice(&bytes[..n]);
                        u64::from_le_bytes(buf)
                    }
                };
                return Ok(word & mask(width));
            }
            Cells::Tracked(b) => &b[range],
        };
        let get = |b: &Option<u8>| b.ok_or("uninitialized byte");
        match (width, bytes) {
            (8, [a]) => return Ok(get(a)? as u64),
            (16, [a, b]) => return Ok(u16::from_le_bytes([get(a)?, get(b)?]) as u64),
            (32, [a, b, c, d]) => {
                return Ok(u32::from_le_bytes([get(a)?, get(b)?, get(c)?, get(d)?]) as u64);
            }
            (64, [a, b, c, d, e, f, g, h]) => {
                return Ok(u64::from_le_bytes([
                    get(a)?,
                    get(b)?,
                    get(c)?,
                    get(d)?,
                    get(e)?,
                    get(f)?,
                    get(g)?,
                    get(h)?,
                ]));
            }
            _ => {
                for (out, byte) in buf.iter_mut().zip(bytes) {
                    *out = get(byte)?;
                }
            }
        }
        Ok(u64::from_le_bytes(buf) & mask(width))
    }

    pub(crate) fn store(&mut self, ptr: u64, width: u32, value: u64) -> Trap<()> {
        let (index, range) = self.locate(ptr, width.div_ceil(8) as usize)?;
        let bytes = match &mut self.storage[index].bytes {
            Cells::Dense(b) => {
                let bytes = &mut b[range];
                match width {
                    8 => bytes[0] = value as u8,
                    16 => bytes.copy_from_slice(&(value as u16).to_le_bytes()),
                    32 => bytes.copy_from_slice(&(value as u32).to_le_bytes()),
                    64 => bytes.copy_from_slice(&value.to_le_bytes()),
                    _ => {
                        let n = bytes.len().min(8);
                        bytes[..n].copy_from_slice(&(value & mask(width)).to_le_bytes()[..n]);
                    }
                }
                return Ok(());
            }
            Cells::Tracked(b) => &mut b[range],
        };
        match (width, bytes) {
            (8, [a]) => *a = Some(value as u8),
            (16, b) => b.copy_from_slice(&(value as u16).to_le_bytes().map(Some)),
            (32, b) => b.copy_from_slice(&(value as u32).to_le_bytes().map(Some)),
            (64, b) => b.copy_from_slice(&value.to_le_bytes().map(Some)),
            (_, b) => {
                for (out, byte) in b.iter_mut().zip((value & mask(width)).to_le_bytes()) {
                    *out = Some(byte)
                }
            }
        }
        Ok(())
    }
}

impl Machine {
    // Only the C locale decimal grammar is supported. Scan a bounded guest
    // string, then write the first unconsumed guest address on success.
    fn decimal_string(&mut self, src: u64) -> Trap<Vec<u8>> {
        let mut bytes = Vec::new();
        loop {
            self.charge(1)?;
            let c = self.load(gep(src, 1, 64, bytes.len() as u64)?, 8)? as u8;
            if c == 0 {
                break;
            }
            if bytes.len() == 65536 {
                return Err("strtod input limit");
            }
            bytes.push(c);
        }
        Ok(bytes)
    }

    pub(crate) fn strtod(&mut self, src: u64, end: u64) -> Trap<u64> {
        let (number, used) = decimal_prefix(&self.decimal_string(src)?)?;
        if end != 0 {
            self.store(end, 64, gep(src, 1, 64, used as u64)?)?;
        }
        Ok(number.to_bits())
    }
}

fn decimal_digits(bytes: &[u8], start: usize) -> usize {
    for (i, byte) in bytes.iter().enumerate().skip(start) {
        if !byte.is_ascii_digit() {
            return i;
        }
    }
    bytes.len()
}

fn decimal_exponent(bytes: &[u8], mark: usize) -> usize {
    if mark == bytes.len() || (bytes[mark] != b'e' && bytes[mark] != b'E') {
        return mark;
    }
    let mut start = mark + 1;
    if start < bytes.len() && (bytes[start] == b'+' || bytes[start] == b'-') {
        start += 1;
    }
    let end = decimal_digits(bytes, start);
    if end == start { mark } else { end }
}

impl Machine {
    // C strings can contain arbitrary nonzero bytes. Stage the complete
    // result, including its terminator, before touching the destination.
    pub(crate) fn format_path(&mut self, fmt: &str, dst: u64, x: u64, y: u64) -> Trap<u64> {
        let mut bytes = match fmt {
            "%lu" => x.to_string().into_bytes(),
            "%s/" | "%s/%lu" => {
                let mut path = self.decimal_string(x)?;
                path.push(b'/');
                if fmt == "%s/%lu" {
                    path.extend_from_slice(y.to_string().as_bytes());
                }
                path
            }
            "/%lu%s" => {
                let mut path = format!("/{x}").into_bytes();
                path.extend_from_slice(&self.decimal_string(y)?);
                path
            }
            _ => return Err("unsupported path format"),
        };
        let len = bytes.len() as u64;
        bytes.push(0);
        self.charge(len + 1)?;
        let (index, range) = self.locate(dst, bytes.len())?;
        self.storage[index].bytes.write(range, &bytes);
        Ok(len)
    }

    pub(crate) fn number_io(&mut self, fmt: &str, io: u64, arg: u64) -> Trap<u64> {
        let text = match fmt {
            "%d" => (arg as i32).to_string(),
            "u%04x" => format!("u{:04x}", arg as u32),
            "%.4x" => format!("{:04x}", arg as u32),
            "%.4X" => format!("{:04X}", arg as u32),
            "%1.15g" => general_decimal(f64::from_bits(arg), 15)?,
            "%1.17g" => general_decimal(f64::from_bits(arg), 17)?,
            "%lg" => {
                let bytes = self.decimal_string(io)?;
                let (x, used) = decimal_prefix(&bytes)?;
                if used == 0 {
                    return Ok(if bytes.iter().all(|b| matches!(b, b' ' | 9..=13)) {
                        u32::MAX as u64
                    } else {
                        0
                    });
                }
                self.store(arg, 64, x.to_bits())?;
                return Ok(1);
            }
            _ => return Err("unsupported number format"),
        };
        self.write_number(io, &text)
    }

    pub(crate) fn write_number(&mut self, io: u64, text: &str) -> Trap<u64> {
        self.charge(text.len() as u64 + 1)?;
        let out = self.access(io, text.len() + 1)?;
        for (byte, value) in out.iter_mut().zip(text.bytes().chain([0])) {
            *byte = Some(value);
        }
        Ok(text.len() as u64)
    }
}

// C %g chooses the notation using the exponent *after* rounding.
fn general_decimal(value: f64, precision: usize) -> Trap<String> {
    if !value.is_finite() {
        return Err("nonfinite number format");
    }
    let scientific = format!("{:.*e}", precision - 1, value);
    let (mantissa, exponent) = scientific
        .split_once('e')
        .ok_or("missing decimal exponent")?;
    let exp = exponent
        .parse::<i32>()
        .map_err(|_| "invalid decimal exponent")?;
    let trim = |s: &str| s.trim_end_matches('0').trim_end_matches('.').to_owned();
    if exp < -4 || exp >= precision as i32 {
        return Ok(format!("{}e{exp:+03}", trim(mantissa)));
    }
    let places = (precision as i32 - 1 - exp) as usize;
    let fixed = format!("{value:.places$}");
    Ok(if places == 0 { fixed } else { trim(&fixed) })
}

fn decimal_prefix(bytes: &[u8]) -> Trap<(f64, usize)> {
    let start = bytes
        .iter()
        .take_while(|&&b| matches!(b, b' ' | 9..=13))
        .count();
    let mut i = start;
    if matches!(bytes.get(i), Some(b'+' | b'-')) {
        i += 1;
    }
    let tail = &bytes[i..];
    if tail.get(..2).is_some_and(|s| s.eq_ignore_ascii_case(b"0x"))
        || tail
            .get(..3)
            .is_some_and(|s| s.eq_ignore_ascii_case(b"inf") || s.eq_ignore_ascii_case(b"nan"))
    {
        return Err("unsupported strtod syntax");
    }
    let digits = i;
    i = decimal_digits(bytes, i);
    if bytes.get(i) == Some(&b'.') {
        i = decimal_digits(bytes, i + 1);
    }
    let mantissa = &bytes[digits..i];
    if mantissa.is_empty() || mantissa == b"." {
        return Ok((0.0, 0));
    }
    i = decimal_exponent(bytes, i);
    let text = std::str::from_utf8(&bytes[start..i]).map_err(|_| "invalid strtod input")?;
    let value = text.parse::<f64>().map_err(|_| "invalid strtod decimal")?;
    Ok((value, i))
}

fn readonly_id(id: u32) -> bool {
    (GLOBAL_BASE..0xc000_0000).contains(&id)
}

impl Machine {
    pub(crate) fn install_writable(&mut self, slot: u32, data: &[u8]) -> Trap<()> {
        let id = 0xc000_0000u32.checked_add(slot).ok_or("global id limit")?;
        if self.heap.contains_key(&id) {
            return Err("duplicate writable global");
        }
        self.check_allocation(data.len())?;
        self.charge(data.len() as u64)?;
        self.heap.insert(id, self.storage.len());
        self.storage.push(Allocation {
            id,
            exception_tag: 0,
            bytes: Cells::Dense(data.to_vec()),
        });
        self.live += data.len();
        Ok(())
    }
}

pub(crate) fn mask(w: u32) -> u64 {
    u64::MAX.checked_shr(64u32.saturating_sub(w)).unwrap_or(0)
}
#[inline]
pub(crate) fn signed(v: u64, w: u32) -> i64 {
    let shift = 64 - w.clamp(1, 64);
    ((v << shift) as i64) >> shift
}

#[inline]
pub(crate) fn gep(ptr: u64, stride: usize, width: u32, index: u64) -> Trap<u64> {
    let displacement = signed(index, width);
    let offset = if stride == 1 {
        // A sum outside i64 cannot fit the signed guest offset either.
        let sum = i64::from(ptr as i32)
            .checked_add(displacement)
            .ok_or("offset overflow")?;
        i32::try_from(sum)
    } else {
        let delta = i128::from(displacement) * stride as i128;
        i32::try_from(i128::from(ptr as i32) + delta)
    }
    .map_err(|_| "offset overflow")?;
    Ok(pack(ptr, offset as u32))
}

// The Verus harness extracts this function's expression directly.
#[inline]
fn pack(ptr: u64, offset: u32) -> u64 {
    (ptr & 0xffff_ffff_0000_0000u64) | (offset as u64)
}

pub(crate) fn bin(op: &str, w: u32, a: u64, b: u64) -> Trap<u64> {
    let m = mask(w);
    let (a, b) = (a & m, b & m);
    let v = match op {
        "fadd" | "fsub" | "fmul" | "fdiv" | "frem" => {
            return match w {
                32 => Ok(u64::from(
                    float_op(op, f32::from_bits(a as u32), f32::from_bits(b as u32))?.to_bits(),
                )),
                64 => Ok(float_op(op, f64::from_bits(a), f64::from_bits(b))?.to_bits()),
                _ => Err("invalid floating width"),
            };
        }
        "add" => a.wrapping_add(b),
        "usub.sat" => a.saturating_sub(b),
        "uadd.sat" => a.saturating_add(b).min(m),
        "sub" => a.wrapping_sub(b),
        "mul" => a.wrapping_mul(b),
        "umulh" if (1..=64).contains(&w) => ((u128::from(a) * u128::from(b)) >> w) as u64,
        "smulh" if (1..=64).contains(&w) => {
            ((i128::from(signed(a, w)) * i128::from(signed(b, w))) >> w) as u64
        }
        "mulhi" if w == 64 => ((u128::from(a) * u128::from(b)) >> 64) as u64,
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

// Classify raw IEEE bits. Host arithmetic could quiet a signaling NaN.
fn fpclass(x: u64, w: u32, classes: u64) -> bool {
    let sign = if w == 32 {
        0x80000000u64
    } else {
        0x8000000000000000u64
    };
    let infinity = if w == 32 {
        0x7f800000u64
    } else {
        0x7ff0000000000000u64
    };
    let normal = if w == 32 {
        0x800000u64
    } else {
        0x10000000000000u64
    };
    let magnitude = x & (sign - 1);
    let negative = x & sign != 0;
    let flag = if magnitude > infinity {
        if magnitude & (normal >> 1) == 0 {
            1u64
        } else {
            2u64
        }
    } else if magnitude == infinity {
        if negative { 4u64 } else { 512u64 }
    } else if magnitude >= normal {
        if negative { 8u64 } else { 256u64 }
    } else if magnitude != 0 {
        if negative { 16u64 } else { 128u64 }
    } else if negative {
        32u64
    } else {
        64u64
    };
    flag & classes != 0
}

// Generated callers pass a literal predicate. Keep the pointer path small
// so they can discard string dispatch without inlining the numeric table.
#[inline(always)]
pub(crate) fn cmp(op: &str, w: u32, a: u64, b: u64) -> Trap<u64> {
    if let Some(predicate) = op.strip_prefix('p') {
        if w != 64 {
            return Err("invalid pointer width");
        }
        return match predicate {
            "eq" => Ok(u64::from(a == b)),
            "ne" => Ok(u64::from(a != b)),
            "ult" if a >> 32 == b >> 32 => Ok(u64::from(a < b)),
            "ule" if a >> 32 == b >> 32 => Ok(u64::from(a <= b)),
            "ugt" if a >> 32 == b >> 32 => Ok(u64::from(a > b)),
            "uge" if a >> 32 == b >> 32 => Ok(u64::from(a >= b)),
            _ => Err("unsupported guest pointer ordering"),
        };
    }
    numeric_cmp(op, w, a, b)
}

fn numeric_cmp(op: &str, w: u32, a: u64, b: u64) -> Trap<u64> {
    let (a, b) = (a & mask(w), b & mask(w));
    Ok(u64::from(match op {
        "is.fpclass" if matches!(w, 32 | 64) => fpclass(a, w, b),
        pred if pred.starts_with('f') => {
            float_cmp(&pred[1..], float_value(a, w)?, float_value(b, w)?)?
        }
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
        "bitcast" if w == out && (1..=64).contains(&w) => a,
        "ptrtoint" | "inttoptr" if w == 64 && out == 64 => a,
        "ptrtoaddr" if w == 64 && out == 64 => {
            // The packed low word wraps at zero without borrowing from the
            // allocation ID. Exposing it would bias a distance by 2^32.
            if (a as i32) < 0 {
                return Err("negative address offset");
            }
            a
        }
        "fptrunc" if w == 64 && out == 32 => u64::from((f64::from_bits(a) as f32).to_bits()),
        "fpext" if w == 32 && out == 64 => f64::from(f32::from_bits(a as u32)).to_bits(),
        "sitofp" | "uitofp" if (1..=64).contains(&w) => match (op, out) {
            ("sitofp", 32) => u64::from((signed(a, w) as f32).to_bits()),
            ("sitofp", 64) => (signed(a, w) as f64).to_bits(),
            ("uitofp", 32) => u64::from(((a & mask(w)) as f32).to_bits()),
            ("uitofp", 64) => ((a & mask(w)) as f64).to_bits(),
            _ => return Err("invalid floating width"),
        },
        "fptoui" | "fptosi" if (1..=64).contains(&out) => {
            // Truncate before testing the exact half-open representable range.
            // Using MAX as f64 would round up at the 64-bit boundary.
            let n = float_value(a, w)?.trunc();
            let is_signed = op == "fptosi";
            let limit = (1u128 << (out - u32::from(is_signed))) as f64;
            let lower = if is_signed { -limit } else { 0.0 };
            if !(lower..limit).contains(&n) {
                return Err("out of range float to integer");
            }
            if is_signed { n as i64 as u64 } else { n as u64 }
        }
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
        "fneg" if matches!(w, 32 | 64) => Ok(value ^ (1u64 << (w - 1))),
        "sqrt" if w == 32 => Ok(u64::from(f32::from_bits(value as u32).sqrt().to_bits())),
        "sqrt" if w == 64 => Ok(f64::from_bits(value).sqrt().to_bits()),
        "floor" if w == 32 => Ok(u64::from(f32::from_bits(value as u32).floor().to_bits())),
        "floor" if w == 64 => Ok(f64::from_bits(value).floor().to_bits()),
        "ceil" if w == 32 => Ok(u64::from(f32::from_bits(value as u32).ceil().to_bits())),
        "ceil" if w == 64 => Ok(f64::from_bits(value).ceil().to_bits()),
        "trunc" if w == 32 => Ok(u64::from(f32::from_bits(value as u32).trunc().to_bits())),
        "trunc" if w == 64 => Ok(f64::from_bits(value).trunc().to_bits()),
        "round" if w == 32 => Ok(u64::from(f32::from_bits(value as u32).round().to_bits())),
        "round" if w == 64 => Ok(f64::from_bits(value).round().to_bits()),
        "roundeven" if w == 32 => Ok(u64::from(
            f32::from_bits(value as u32).round_ties_even().to_bits(),
        )),
        "roundeven" if w == 64 => Ok(f64::from_bits(value).round_ties_even().to_bits()),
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

// Keep arithmetic at the declared precision. Only comparisons and conversions
// use the exact embedding of non-NaN binary32 into binary64.
fn float_op<T>(op: &str, a: T, b: T) -> Trap<T>
where
    T: std::ops::Add<Output = T>
        + std::ops::Sub<Output = T>
        + std::ops::Mul<Output = T>
        + std::ops::Div<Output = T>
        + std::ops::Rem<Output = T>,
{
    Ok(match op {
        "fadd" => a + b,
        "fsub" => a - b,
        "fmul" => a * b,
        "fdiv" => a / b,
        "frem" => a % b,
        _ => return Err("invalid floating op"),
    })
}

fn float_value(a: u64, w: u32) -> Trap<f64> {
    match w {
        32 => Ok(f64::from(f32::from_bits(a as u32))),
        64 => Ok(f64::from_bits(a)),
        _ => Err("invalid floating width"),
    }
}

fn float_cmp(pred: &str, a: f64, b: f64) -> Trap<bool> {
    let unordered = a.is_nan() || b.is_nan();
    Ok(match pred {
        "false" => false,
        "true" => true,
        "ord" => !unordered,
        "uno" => unordered,
        "oeq" => a == b,
        "one" => !unordered && a != b,
        "olt" => a < b,
        "ole" => a <= b,
        "ogt" => a > b,
        "oge" => a >= b,
        "ueq" => unordered || a == b,
        "une" => a != b,
        "ult" => unordered || a < b,
        "ule" => unordered || a <= b,
        "ugt" => unordered || a > b,
        "uge" => unordered || a >= b,
        _ => return Err("invalid floating predicate"),
    })
}

pub(crate) fn fma(w: u32, a: u64, b: u64, c: u64) -> Trap<u64> {
    match w {
        32 => Ok(u64::from(
            f32::from_bits(a as u32)
                .mul_add(f32::from_bits(b as u32), f32::from_bits(c as u32))
                .to_bits(),
        )),
        64 => Ok(f64::from_bits(a)
            .mul_add(f64::from_bits(b), f64::from_bits(c))
            .to_bits()),
        _ => Err("invalid floating width"),
    }
}

#[cfg(test)]
#[test]
fn dense_hint_never_accepts_a_retired_id() {
    let mut m = Machine::new(1_000);
    let first = m.heap_alloc(4, true).unwrap();
    let second = m.alloc(4).unwrap();
    let moved = m.heap_alloc(4, true).unwrap();
    m.store(moved, 32, 0x12345678).unwrap();
    m.heap_free(first).unwrap();
    // The moved heap allocation now occupies the first allocation's slot.
    assert_eq!(m.load(first, 8), Err("invalid allocation"));
    assert_eq!(m.load(moved, 32), Ok(0x12345678));
    m.restore(0);
    let new = m.alloc(4).unwrap();
    m.store(new, 8, 73).unwrap();
    // Reusing a dense slot must not make a restored stack address valid.
    assert_eq!(m.store(second, 8, 9), Err("invalid allocation"));
    assert_eq!(m.load(new, 8), Ok(73));
    let resized = m.heap_resize(moved, 8).unwrap();
    assert_eq!(m.load(moved, 8), Err("invalid allocation"));
    assert_eq!(m.load(resized, 32), Ok(0x12345678));
    assert_eq!(m.load(0, 8), Err("invalid allocation"));
}

#[cfg(test)]
#[test]
fn byte_gep_matches_wide_offsets_at_boundaries() {
    let id = 0x1234_5678_u64 << 32;
    for base in [i32::MIN, -1, 0, 1, i32::MAX] {
        let ptr = id | u64::from(base as u32);
        for index in [i64::MIN, -1, 0, 1, i64::MAX] {
            let sum = i128::from(base) + i128::from(index);
            let expected = i32::try_from(sum)
                .map(|n| id | u64::from(n as u32))
                .map_err(|_| "offset overflow");
            assert_eq!(gep(ptr, 1, 64, index as u64), expected);
        }
    }
    assert_eq!(gep(id, 1, 8, 255), Ok(id | u64::from(u32::MAX)));
    assert_eq!(gep(id, 2, 64, 1 << 63), Err("offset overflow"));
}

#[cfg(test)]
#[test]
fn persistent_meter_and_initialization() {
    let mut m = Machine::new(0);
    assert!(m.first_entry());
    assert!(!m.first_entry());
    m.refuel(12);
    assert_eq!(m.charge(12), Ok(()));
    assert_eq!(m.charge(1), Err("out of fuel"));
    m.refuel(7);
    assert_eq!(m.charge(7), Ok(()));
    assert!(!m.first_entry());
}

#[cfg(test)]
#[test]
fn allocation_ids_stop_before_globals() {
    let mut m = Machine::new(8);
    m.next_id = GLOBAL_BASE - 2;
    let p = m.heap_alloc(1, true).unwrap();
    assert_eq!(p, u64::from(GLOBAL_BASE - 1) << 32);
    assert_eq!(m.alloc(1), Err("allocation id limit"));
    assert_eq!(m.heap_resize(p, 2), Err("allocation id limit"));
    assert_eq!(m.load(p, 8), Ok(0));
    m.heap_free(p).unwrap();
    assert_eq!(m.heap_alloc(1, true), Err("allocation id limit"));
}

#[cfg(test)]
#[test]
fn checkpoint_lifetime_and_frame_floor() {
    let mut m = Machine::new(64);
    let initial = m.stack_save();
    assert_eq!(initial, 0x9000_0000_0000_0000);
    assert!(m.stack_restore(initial + 1, 0).is_err());
    let a = m.stack_array(4, 3).unwrap();
    assert_eq!(a, 1 << 32);
    assert_eq!((m.live, m.fuel), (12, 52));
    let saved = m.stack_save();
    assert_eq!(saved, initial + 131073);
    assert!(m.stack_restore(saved ^ 0x1000_0000_0000_0000, 0).is_err());
    assert!(m.stack_restore(initial, 1).is_err());
    assert!(m.stack_restore(saved, 1).is_ok());
    let heap = m.heap_alloc(3, true).unwrap();
    let b = m.stack_array(1, 5).unwrap();
    m.store(a, 8, 43).unwrap();
    let stale = m.stack_save();
    m.stack_restore(saved, 1).unwrap();
    assert_eq!(m.live, 15);
    assert_eq!(m.load(a, 8), Ok(43));
    assert!(m.access(b, 1).is_err());
    assert_eq!(m.load(heap, 8), Ok(0));
    let replacement = m.stack_array(1, 5).unwrap();
    assert_ne!(b, replacement);
    assert!(m.stack_restore(stale, 1).is_err());
    assert!(m.stack_restore(0, 0).is_err());
    m.stack_restore(initial, 0).unwrap();
    assert_eq!(m.live, 3);
    assert_eq!(m.load(heap, 8), Ok(0));
    // Exercise the high bit of the depth field on a real valid stack.
    let mut full = Machine::new(0);
    for _ in 0..65536 {
        full.stack_array(0, 0).unwrap();
    }
    let limit = full.stack_save();
    full.stack_restore(limit, 65536).unwrap();
    assert_eq!(full.mark(), 65536);
    assert_eq!(
        Machine::checkpoint(0x7fff_ffff, 65536),
        0x9000_ffff_ffff_0000
    );
}

#[cfg(test)]
#[test]
fn stack_array_checks_before_committing() {
    let mut m = Machine::new(8);
    assert_eq!(m.stack_array(2, u64::MAX), Err("allocation overflow"));
    assert_eq!(m.stack_array(4, 3), Err("out of fuel"));
    assert_eq!(m.stack_array(1, 16_777_217), Err("memory limit"));
    assert_eq!((m.mark(), m.live, m.fuel, m.next_id), (0, 0, 8, 0));
    let ptr = m.stack_array(2, 4).unwrap();
    assert!(m.access(ptr, 8).is_ok());
    assert!(m.access(ptr, 9).is_err());
    assert_eq!(m.fuel, 0);
    assert!(m.stack_array(0, u64::MAX).is_ok());
    let mut exhausted = Machine::new(1);
    exhausted.next_id = GLOBAL_BASE - 1;
    assert_eq!(exhausted.stack_array(1, 1), Err("allocation id limit"));
    assert_eq!(exhausted.fuel, 1);
}

#[cfg(test)]
#[test]
fn exception_payload_must_be_a_fresh_exact_heap_object() {
    let mut m = Machine::new(32);
    let p = m.heap_alloc(4, false).unwrap();
    let s = m.alloc(4).unwrap();
    assert_eq!(m.enter_pad(0, Some(0)), Err("missing exception"));
    m.exception = Some(p);
    assert_eq!(m.enter_pad(!0, Some(0)), Err("untagged exception payload"));
    assert!(m.tag_exception(s, 1, 4).is_err());
    assert!(m.tag_exception(p + 1, 1, 4).is_err());
    for (tag, size) in [(0, 4), (16, 4), (255, 4), (1, 3), (1, 5)] {
        assert_eq!(
            m.tag_exception(p, tag, size),
            Err("invalid exception payload")
        );
    }
    m.tag_exception(p, 14, 4).unwrap();
    assert_eq!(m.tag_exception(p, 1, 4), Err("invalid exception payload"));
    m.heap_free(p).unwrap();
    assert_eq!(m.enter_pad(!0, Some(1)), Err("invalid heap pointer"));
    assert_eq!(m.exception, Some(p));
    let q = m.heap_alloc(4, false).unwrap();
    m.exception = Some(q);
    assert_eq!(m.enter_pad(!0, None), Err("untagged exception payload"));
}

#[cfg(test)]
#[test]
fn resize_preserves_bytes_but_retires_the_exception_tag() {
    let mut m = Machine::new(8);
    let old = m.heap_alloc(4, false).unwrap();
    m.store(old, 32, 0x1234_5678).unwrap();
    m.tag_exception(old, 14, 4).unwrap();
    m.exception = Some(old);
    assert_eq!(m.heap_resize(old, 5), Err("out of fuel"));
    assert_eq!(m.enter_pad(!0, None), Ok(Some((old, 14))));

    let fresh = m.heap_resize(old, 4).unwrap();
    assert_ne!(fresh, old);
    assert_eq!(m.load(fresh, 32), Ok(0x1234_5678));
    m.exception = Some(old);
    assert_eq!(m.enter_pad(!0, None), Err("invalid heap pointer"));
    m.exception = Some(fresh);
    assert_eq!(m.enter_pad(!0, None), Err("untagged exception payload"));
    m.tag_exception(fresh, 1, 4).unwrap();
    assert_eq!(m.enter_pad(!0, None), Ok(Some((fresh, 1))));
}

#[cfg(test)]
#[test]
fn exception_dispatch_preserves_unmatched_payload_through_compaction() {
    for tag in 1..=15 {
        let mut m = Machine::new(32);
        let discard = m.heap_alloc(4, false).unwrap();
        let p = m.heap_alloc(4, false).unwrap();
        m.tag_exception(p, tag, 4).unwrap();
        m.heap_free(discard).unwrap();
        let matching = 1u16 << tag;
        for mask in [0, matching, !matching, 0xffff, 0x5aaa, 0x3555] {
            for fallback in [None, Some(0), Some(16)] {
                m.exception = Some(p);
                let selected = if mask & matching != 0 {
                    Some(tag)
                } else {
                    fallback
                };
                assert_eq!(
                    m.enter_pad(mask, fallback),
                    Ok(selected.map(|id| (p, id.into())))
                );
                assert_eq!(m.exception, selected.is_none().then_some(p));
            }
        }
        assert_eq!((m.live, m.fuel), (4, 24));
    }
}

#[cfg(test)]
#[test]
fn catch_adjustment_uses_the_dynamic_type_even_for_equal_widths() {
    let mut m = Machine::new(128);
    for tag in 1..=15 {
        let p = m.heap_alloc(8, false).unwrap();
        assert_eq!(m.catch_value(p), Err("invalid catch object"));
        m.tag_exception(p, tag, 8).unwrap();
        for payload in [0, 42, u64::MAX] {
            m.store(p, 64, payload).unwrap();
            assert_eq!(m.catch_value(p), Ok(if tag == 15 { payload } else { p }));
        }
        m.heap_free(p).unwrap();
        assert_eq!(m.catch_value(p), Err("invalid heap pointer"));
    }
    assert_eq!(m.live, 0);
}

#[cfg(test)]
#[path = "template_tests.rs"]
mod template_tests;
