// Included only for global-free entry points without stores, calls or allocations.
// The buffer is the sole guest allocation. Its ID and offset remain virtual.
#[inline]
fn view_load(bytes: &[u8], ptr: u64, width: u32) -> Trap<u64> {
    if ptr >> 32 != 1 {
        return Err("invalid allocation");
    }
    let n = width.div_ceil(8) as usize;
    let contents = bytes
        .get(ptr as u32 as usize..)
        .and_then(|tail| tail.get(..n))
        .ok_or("out of bounds")?;
    let mut word = [0; 8];
    word.get_mut(..n)
        .ok_or("invalid load width")?
        .copy_from_slice(contents);
    Ok(u64::from_le_bytes(word) & mask(width))
}

// Retain both transfer charges and their error order, even though all bytes
// are initialized, cannot be modified and therefore need no physical copy.
#[inline(always)]
fn view_call(
    bytes: &[u8],
    args: &[u64],
    mut fuel: u64,
    execute: impl FnOnce(&[u8], &[u64], &mut u64) -> Trap<u64>,
) -> Trap<u64> {
    if args.len() >= 65536 {
        return Err("argument count");
    }
    let size = bytes.len() as u64;
    fuel = fuel.checked_sub(size).ok_or("out of fuel")?;
    if bytes.len() > MEMORY_LIMIT {
        return Err("memory limit");
    }
    let result = execute(bytes, args, &mut fuel)?;
    fuel.checked_sub(size).ok_or("out of fuel")?;
    Ok(result)
}
