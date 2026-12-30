// Leaf entry blocks allocate at most STACK_SLOTS slots, each at most 8 bytes.
// No heap objects, nested frames or globals can interrupt the dense ID interval.
struct Machine {
    installed: bool,
    fuel: u64,
    next_id: u32,
    depth: usize,
    slots: [(usize, [Option<u8>; 8]); STACK_SLOTS],
    buffer: Option<Vec<Option<u8>>>,
}
impl Machine {
    pub(crate) fn new(fuel: u64) -> Self {
        Self {
            installed: false,
            fuel,
            next_id: 0,
            depth: 0,
            slots: [(0, [None; 8]); STACK_SLOTS],
            buffer: None,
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
    fn alloc_buffer(&mut self, input: &[u8]) -> Trap<u64> {
        if input.len() > MEMORY_LIMIT {
            return Err("memory limit");
        }
        self.next_id = 1;
        self.buffer = Some(input.iter().copied().map(Some).collect());
        Ok(1u64 << 32)
    }
    pub(crate) fn alloc(&mut self, size: u64) -> Trap<u64> {
        let n = usize::try_from(size).map_err(|_| "allocation size")?;
        let live = self.slots[..self.depth].iter().map(|s| s.0).sum::<usize>()
            + self.buffer.as_ref().map_or(0, Vec::len);
        if n > 8 || self.depth >= STACK_SLOTS || n > MEMORY_LIMIT - live {
            return Err("memory limit");
        }
        if self.next_id >= GLOBAL_BASE - 1 {
            return Err("allocation id limit");
        }
        self.next_id += 1;
        self.slots[self.depth] = (n, [None; 8]);
        self.depth += 1;
        Ok(u64::from(self.next_id) << 32)
    }
    pub(crate) fn mark(&self) -> usize {
        self.depth
    }
    pub(crate) fn restore(&mut self, mark: usize) {
        self.depth = mark;
    }
    fn dense_buffer(&self, _ptr: u64, _n: usize) -> Trap<Option<&[u8]>> {
        Ok(None)
    }
    pub(crate) fn access(&mut self, ptr: u64, n: usize) -> Trap<&mut [Option<u8>]> {
        let id = (ptr >> 32) as u32;
        if readonly_id(id) {
            return Err("read-only global");
        }
        let offset = ptr as u32 as usize;
        let bytes = if id == 1 && self.buffer.is_some() {
            self.buffer.as_deref_mut().ok_or("invalid allocation")?
        } else {
            let index = leaf_index(id, self.next_id, self.depth)?;
            let slot = self.slots[..self.depth]
                .get_mut(index)
                .ok_or("invalid allocation")?;
            &mut slot.1[..slot.0]
        };
        let end = offset.checked_add(n).ok_or("out of bounds")?;
        bytes.get_mut(offset..end).ok_or("out of bounds")
    }
    pub(crate) fn load(&mut self, ptr: u64, width: u32) -> Trap<u64> {
        let mut buf = [0; 8];
        if readonly_id((ptr >> 32) as u32) {
            return Err("invalid allocation");
        }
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

fn readonly_id(id: u32) -> bool {
    (GLOBAL_BASE..0xc000_0000).contains(&id)
}
