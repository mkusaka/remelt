// Execute only complete iterations before the last one. The ordinary
// body still produces all live-out registers, tests the exit and accounts
// for any error in the final iteration. A failed guard has no effects.
fn copy_prefix(
    m: &mut Machine,
    src: u64,
    dst: u64,
    end: u64,
    stride: u64,
    cost: u64,
    loads: bool,
) -> Trap<u64> {
    if dst >> 32 != end >> 32 || end <= dst || end - dst <= stride {
        return Ok(0);
    }
    let iterations = (end - dst - 1) / stride;
    let bytes = iterations * stride;
    let fuel = iterations * cost;
    if fuel > m.fuel {
        return Ok(0);
    }
    let Ok((d, to)) = m.locate(dst, bytes as usize) else {
        return Ok(0);
    };
    // Immutable sources are disjoint from every writable destination.
    // Validate the full prefix before charging, including on a miss.
    if readonly_id((src >> 32) as u32) {
        if Machine::global_slice(&m.globals, src, bytes as usize).is_err() {
            return Ok(0);
        }
        m.charge(fuel - bytes)?;
        m.copy(dst, src, bytes, false)?;
        return Ok(bytes);
    }
    let Ok((s, from)) = m.locate(src, bytes as usize) else {
        return Ok(0);
    };
    let gap = from.start.abs_diff(to.start);
    if s == d && gap < stride as usize {
        return Ok(0);
    }
    // A forward overlap reads a repeating prefix. The tail of the source
    // has not necessarily been initialized yet. Intrinsic copies transport
    // initialization bits directly, while scalar loads must observe them.
    let initial = if s == d && from.start < to.start {
        gap.min(from.len())
    } else {
        from.len()
    };
    if loads
        && let Cells::Tracked(b) = &m.storage[s].bytes
        && b[from.start..from.start + initial]
            .iter()
            .any(Option::is_none)
    {
        return Ok(0);
    }
    // Each m.copy charges its own length. Scalar loops have eight
    // instructions for at most eight bytes. Intrinsics pay both costs.
    m.charge(fuel - bytes)?;
    if initial == from.len() {
        m.copy(dst, src, bytes, true)?;
    } else {
        // Each completed copy doubles the available initialized prefix.
        // Adjacent source and destination slices never overlap.
        let mut done = 0;
        while done < bytes {
            let n = (bytes - done).min(initial as u64 + done);
            m.copy(dst + done, src, n, false)?;
            done += n;
        }
    }
    Ok(bytes)
}
