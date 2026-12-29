// Shared by the interpreter and the general generated backend.
// Copy back only on success, after checking all bytes for initialization.
fn with_buffer(
    bytes: &mut [u8],
    args: &[u64],
    fuel: u64,
    execute: impl FnOnce(&mut Machine, &mut [u64]) -> Trap<u64>,
) -> Trap<u64> {
    if args.len() >= 65536 {
        return Err("argument count");
    }
    let mut machine = Machine::new(fuel);
    let size = bytes.len() as u64;
    machine.charge(size)?;
    let ptr = machine.alloc(size)?;
    for (slot, &b) in machine
        .access(ptr, bytes.len())?
        .iter_mut()
        .zip(bytes.iter())
    {
        *slot = Some(b);
    }
    let mut all = Vec::with_capacity(args.len() + 1);
    all.push(ptr);
    all.extend_from_slice(args);
    let result = execute(&mut machine, &mut all)?;
    machine.charge(size)?;
    let output = machine.access(ptr, bytes.len())?;
    if output.iter().any(Option::is_none) {
        return Err("uninitialized output");
    }
    for (slot, value) in bytes.iter_mut().zip(output) {
        *slot = value.ok_or("uninitialized output")?;
    }
    Ok(result)
}
