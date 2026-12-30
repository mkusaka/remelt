// Callers check the public argument limit before charging for the input.
// Keep common signatures on the stack and preserve wide-call error ordering.
#[inline]
fn buffer_arguments<const N: usize>(
    pointer: u64,
    args: &[u64],
    execute: impl FnOnce(&mut [u64]) -> Result<u64, &'static str>,
) -> Result<u64, &'static str> {
    let count = args.len().checked_add(1).ok_or("argument count")?;
    let mut inline = [0; N];
    let mut spill;
    let words = if let Some(short) = inline.get_mut(..count) {
        short
    } else {
        spill = vec![0; count];
        &mut spill[..]
    };
    words[0] = pointer;
    words[1..].copy_from_slice(args);
    execute(words)
}

// The guest allocation initially occupies slot zero. Place it at the
// declared pointer position while preserving the order of all scalars.
#[inline(always)]
fn position_buffer(all: &mut [u64], position: usize) -> Result<(), &'static str> {
    if position >= all.len() {
        return Err("argument count");
    }
    let pointer = all[0];
    for index in 0..position {
        all[index] = all[index + 1];
    }
    all[position] = pointer;
    Ok(())
}
