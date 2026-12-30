// A successful load already validated the destination range. Hold an
// index rather than a borrow while evaluating intervening reads, which
// may alias the destination and must still observe the original bytes.
#[inline(always)]
fn read_for_update<const N: usize>(m: &mut Machine, ptr: u64) -> Trap<(u64, Option<usize>)> {
    if readonly_id((ptr >> 32) as u32) {
        // A read-only load may succeed. Its store error must come after
        // any intervening trap. Signal it only at the matching store.
        return Ok((m.load(ptr, (N * 8) as u32)?, None));
    }
    let (slot, range) = m.locate(ptr, N)?;
    read_location::<N>(m, slot, range)
}

#[inline(always)]
fn read_location<const N: usize>(
    m: &Machine,
    slot: usize,
    range: std::ops::Range<usize>,
) -> Trap<(u64, Option<usize>)> {
    let mut word = [0; 8];
    match &m.storage[slot].bytes {
        Cells::Dense(b) => word[..N].copy_from_slice(&b[range]),
        Cells::Tracked(b) => {
            let bytes = &b[range];
            for i in 0..N {
                word[i] = bytes[i].ok_or("uninitialized byte")?;
            }
        }
    }
    Ok((u64::from_le_bytes(word), Some(slot)))
}

#[inline(always)]
fn write_update<const N: usize>(
    m: &mut Machine,
    ptr: u64,
    slot: Option<usize>,
    value: u64,
) -> Trap<()> {
    let index = slot.ok_or("read-only global")?;
    let start = ptr as u32 as usize;
    m.storage[index]
        .bytes
        .write(start..start + N, &value.to_le_bytes()[..N]);
    Ok(())
}
