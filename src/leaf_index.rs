#[inline]
fn leaf_index(id: u32, next_id: u32, depth: usize) -> Trap<usize> {
    let first = next_id - depth as u32 + 1;
    if id < first || id > next_id {
        return Err("invalid allocation");
    }
    Ok((id - first) as usize)
}
