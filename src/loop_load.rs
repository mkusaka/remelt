// A failed probe never consumes fuel or reports an early trap. The
// ordinary load decides the outcome at its original program position.
#[inline(always)]
fn loop_load<const N: usize>(
    m: &mut Machine,
    ptr: u64,
    hint: Option<usize>,
) -> Trap<(u64, Option<usize>)> {
    let Some(slot) = hint else {
        return read_for_update::<N>(m, ptr);
    };
    let start = ptr as u32 as usize;
    let end = start.checked_add(N).ok_or("out of bounds")?;
    if end > m.storage[slot].bytes.len() {
        return Err("out of bounds");
    }
    read_location::<N>(m, slot, start..end)
}
