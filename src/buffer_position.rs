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
