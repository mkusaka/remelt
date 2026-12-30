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

#[inline]
fn view_window<const N: usize>(bytes: &[u8], base: u64) -> Trap<&[u8; N]> {
    if base >> 32 != 1 {
        return Err("invalid allocation");
    }
    bytes
        .get(base as u32 as usize..)
        .and_then(|tail| tail.first_chunk::<N>())
        .ok_or("out of bounds")
}

// A successful slice bounds every index and signed displacement by the
// guest memory limit. A miss is not a guest error and leaves fuel intact.
#[inline(always)]
fn view_stream<const N: usize>(
    bytes: &[u8],
    base: u64,
    start: u64,
    end: u64,
) -> Option<&[[u8; N]]> {
    if base >> 32 != 1 || start >= end {
        return None;
    }
    let tail = bytes.get(base as u32 as usize..)?;
    let (chunks, _) = tail.as_chunks::<N>();
    if end > chunks.len() as u64 {
        return None;
    }
    chunks.get(start as usize..end as usize)
}

// Retain both transfer charges and their error order, even though all bytes
// are initialized, cannot be modified and therefore need no physical copy.
#[inline(always)]
fn view_transfer(
    bytes: &[u8],
    mut fuel: u64,
    execute: impl FnOnce(&mut u64) -> Trap<u64>,
) -> Trap<u64> {
    let size = bytes.len() as u64;
    fuel = fuel.checked_sub(size).ok_or("out of fuel")?;
    if bytes.len() > MEMORY_LIMIT {
        return Err("memory limit");
    }
    let result = execute(&mut fuel)?;
    fuel.checked_sub(size).ok_or("out of fuel")?;
    Ok(result)
}

#[inline(always)]
fn view_call(
    bytes: &[u8],
    args: &[u64],
    fuel: u64,
    execute: impl FnOnce(&[u8], u64, &[u64], &mut u64) -> Trap<u64>,
) -> Trap<u64> {
    if args.len() >= 65536 {
        return Err("argument count");
    }
    view_transfer(bytes, fuel, |remaining| {
        execute(bytes, 1u64 << 32, args, remaining)
    })
}

#[inline(always)]
fn direct_buffer(name: &str, bytes: &[u8], args: &[u64], fuel: u64) -> Option<Trap<u64>> {
    direct_positioned::<0>(name, bytes, args, fuel)
}

// N is the validated register-bounded arity, never the caller's input length.
// Keep the zero-position case free of argument staging. For other positions
// move just the words and leave the caller's bytes in place.
#[inline(always)]
fn view_positioned<const POS: usize, const N: usize>(
    bytes: &[u8],
    args: &[u64],
    fuel: u64,
    execute: impl FnOnce(&[u8], u64, &[u64], &mut u64) -> Trap<u64>,
) -> Trap<u64> {
    if POS == 0 {
        return view_call(bytes, args, fuel, execute);
    }
    view_call(bytes, args, fuel, |bytes, base, args, remaining| {
        let mut words = [0; N];
        let (first, rest) = words.split_first_mut().ok_or("argument count")?;
        if args.len() != rest.len() {
            return Err("argument count");
        }
        *first = base;
        rest.copy_from_slice(args);
        position_buffer(&mut words, POS)?;
        execute(bytes, words[0], &words[1..], remaining)
    })
}

#[inline(always)]
fn view_region<const POINTER: bool>(
    bytes: &[u8],
    args: &[RegionArg],
    fuel: u64,
    execute: impl FnOnce(&[u8], u64, &[u64], &mut u64) -> Trap<u64>,
) -> Trap<u64> {
    let base = 1u64 << 32;
    let size = bytes.len() as u64;
    view_transfer(bytes, fuel, |remaining| {
        let value = region_words(args, base, size, |words| {
            // The first i64 can be an arbitrary scalar, null or an interior
            // address. Only a guest load interprets its allocation and offset.
            let (&first, rest) = words.split_first().ok_or("argument count")?;
            execute(bytes, first, rest, remaining)
        })?;
        // Reject a foreign result before charging output fuel, like with_buffer.
        if POINTER {
            region_result(value, base, size)
        } else {
            Ok(value)
        }
    })
}
