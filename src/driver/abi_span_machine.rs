fn remelt_run_spans<const POINTER: bool>(
    name: &str,
    bytes: &mut [u8],
    args: &[u64],
    descriptors: &[RemeltWireSpan],
    fuel: u64,
) -> Trap<u64> {
    let groups = remelt_span_layout(descriptors, bytes.len())?;
    let mut m = Machine::new(fuel);
    m.charge(bytes.len() as u64)?;
    // Install each external allocation before globals or guest stack frames.
    // Check the ID correspondence instead of assuming allocator behavior.
    for (i, g) in groups.iter().enumerate() {
        let input = &bytes[g.start..g.end];
        let base = m.alloc(input.len() as u64)?;
        if base != ((i as u64 + 1) << 32) {
            return Err("span allocation");
        }
        for (slot, &b) in m.access(base, input.len())?.iter_mut().zip(input) {
            *slot = Some(b);
        }
    }
    let value = execute(name, args, &mut m)?;
    if POINTER {
        remelt_span_result(value, &groups)?;
    }
    m.charge(bytes.len() as u64)?;
    // Validate all allocations before publishing any write. The source
    // and destination are separate until after the last possible trap.
    let mut result = Vec::with_capacity(bytes.len());
    for (i, g) in groups.iter().enumerate() {
        let output = m.access((i as u64 + 1) << 32, g.end - g.start)?;
        for (&slot, &original) in output.iter().zip(&bytes[g.start..g.end]) {
            let b = slot.ok_or("uninitialized output")?;
            if g.input_only && b != original {
                return Err("modified input");
            }
            result.push(b);
        }
    }
    bytes.copy_from_slice(&result);
    Ok(value)
}
