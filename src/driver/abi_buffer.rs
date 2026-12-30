enum StagedBytes {
    Inline { data: [u8; 16], len: usize },
    Heap(Vec<u8>),
}

struct Staging {
    id: u64,
    bytes: StagedBytes,
}
struct BufferSlot(Option<Staging>);

impl BufferSlot {
    fn allocate(&mut self, size: u64) -> Option<u64> {
        if self.0.is_some() || size > 16 * 1024 * 1024 {
            return None;
        }
        let id = remelt_issue()?;
        let len = size as usize;
        let bytes = if len <= 16 {
            StagedBytes::Inline { data: [0; 16], len }
        } else {
            let mut bytes = Vec::new();
            bytes.try_reserve_exact(len).ok()?;
            bytes.resize(len, 0);
            StagedBytes::Heap(bytes)
        };
        self.0 = Some(Staging { id, bytes });
        Some(id)
    }

    fn bytes(&mut self, id: u64) -> Option<&mut [u8]> {
        let buffer = self.0.as_mut().filter(|b| b.id == id)?;
        match &mut buffer.bytes {
            StagedBytes::Inline { data, len } => data.get_mut(..*len),
            StagedBytes::Heap(bytes) => Some(bytes),
        }
    }

    fn write(&mut self, id: u64, offset: u64, value: u8) -> Option<u32> {
        *self.bytes(id)?.get_mut(usize::try_from(offset).ok()?)? = value;
        Some(0)
    }

    fn read(&mut self, id: u64, offset: u64) -> Option<i32> {
        Some(i32::from(
            *self.bytes(id)?.get(usize::try_from(offset).ok()?)?,
        ))
    }

    fn free(&mut self, id: u64) -> Option<u32> {
        self.bytes(id)?;
        self.0 = None;
        Some(0)
    }
}

thread_local! {
    static STAGING: std::cell::RefCell<BufferSlot> = std::cell::RefCell::new(BufferSlot(None));
}

fn remelt_slot<T>(f: impl FnOnce(&mut BufferSlot) -> Option<T>) -> Option<T> {
    STAGING
        .try_with(|cell| f(&mut *cell.try_borrow_mut().ok()?))
        .ok()?
}

fn remelt_stage<T>(id: u64, f: impl FnOnce(&mut [u8]) -> Option<T>) -> Option<T> {
    remelt_slot(|slot| f(slot.bytes(id)?))
}

pub extern "C" fn remelt_bridge_new_export(size: u64) -> u64 {
    remelt_slot(|slot| slot.allocate(size)).unwrap_or(0)
}

pub extern "C" fn remelt_bridge_write_export(id: u64, offset: u64, value: u8) -> u32 {
    remelt_slot(|slot| slot.write(id, offset, value)).unwrap_or(2)
}

pub extern "C" fn remelt_bridge_read_export(id: u64, offset: u64) -> i32 {
    remelt_slot(|slot| slot.read(id, offset)).unwrap_or(-1)
}

pub extern "C" fn remelt_bridge_free_export(id: u64) -> u32 {
    remelt_slot(|slot| slot.free(id)).unwrap_or(2)
}

impl BufferSlot {
    fn part(&mut self, id: u64, offset: u64, count: u8) -> Option<&mut [u8]> {
        if !(1..=8).contains(&count) {
            return None;
        }
        self.bytes(id)?
            .get_mut(usize::try_from(offset).ok()?..)?
            .get_mut(..usize::from(count))
    }

    fn write_word(&mut self, id: u64, offset: u64, count: u8, value: u64) -> Option<u32> {
        let dst = self.part(id, offset, count)?;
        dst.copy_from_slice(&value.to_le_bytes()[..dst.len()]);
        Some(0)
    }

    fn read_word(&mut self, id: u64, offset: u64, count: u8) -> Option<u64> {
        let src = self.part(id, offset, count)?;
        let mut bytes = [0; 8];
        bytes[..src.len()].copy_from_slice(src);
        Some(u64::from_le_bytes(bytes))
    }
}

#[repr(C)]
pub struct RemeltBufferWord {
    pub status: u32,
    pub value: u64,
}

pub extern "C" fn remelt_bridge_size_export(id: u64) -> u64 {
    remelt_stage(id, |bytes| Some(bytes.len() as u64)).unwrap_or(u64::MAX)
}

pub extern "C" fn remelt_bridge_store_export(id: u64, offset: u64, count: u8, value: u64) -> u32 {
    remelt_slot(|slot| slot.write_word(id, offset, count, value)).unwrap_or(2)
}

pub extern "C" fn remelt_bridge_load_export(id: u64, offset: u64, count: u8) -> RemeltBufferWord {
    match remelt_slot(|slot| slot.read_word(id, offset, count)) {
        Some(value) => RemeltBufferWord { status: 0, value },
        None => RemeltBufferWord {
            status: 2,
            value: 0,
        },
    }
}
