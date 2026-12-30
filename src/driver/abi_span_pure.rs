// Register-only programs never dereference the tokens. Keep validation,
// pointer conversion and transfer charges identical to the general path.
fn remelt_run_spans<const POINTER: bool>(
    name: &str,
    bytes: &mut [u8],
    args: &[u64],
    descriptors: &[RemeltWireSpan],
    fuel: u64,
) -> Trap<u64> {
    let groups = remelt_span_layout(descriptors, bytes.len())?;
    let mut remaining = fuel.checked_sub(bytes.len() as u64).ok_or("out of fuel")?;
    let result = region_entry(name, args, &mut remaining)?;
    if POINTER {
        remelt_span_result(result, &groups)?;
    }
    remaining
        .checked_sub(bytes.len() as u64)
        .ok_or("out of fuel")?;
    Ok(result)
}
