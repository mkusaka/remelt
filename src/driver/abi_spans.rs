// Host addresses stay in C. A nonzero token holds the one-based allocation
// ordinal in the upper word and its checked byte offset in the lower word.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RemeltWireSpan {
    token: u64,
    extent: u64,
}

#[derive(Clone, Copy)]
struct RemeltSpanLayout {
    start: usize,
    end: usize,
    input_only: bool,
}

fn remelt_span_layout(descriptors: &[RemeltWireSpan], size: usize) -> Trap<Vec<RemeltSpanLayout>> {
    let mut groups: Vec<RemeltSpanLayout> = Vec::new();
    let mut cursor = 0usize;
    for &span in descriptors {
        if span.token == 0 && span.extent == 0 {
            continue;
        }
        let group = (span.token >> 32) as usize;
        let offset = span.token as u32 as usize;
        let input_only = span.extent >> 63 != 0;
        let len = usize::try_from(span.extent & (u64::MAX >> 1)).map_err(|_| "span size")?;
        if group == 0 || group > groups.len() + 1 || offset > len {
            return Err("span argument");
        }
        if group == groups.len() + 1 {
            let end = cursor.checked_add(len).ok_or("span size")?;
            if end > size {
                return Err("span size");
            }
            groups.push(RemeltSpanLayout {
                start: cursor,
                end,
                input_only,
            });
            cursor = end;
        } else {
            let previous = groups[group - 1];
            if previous.input_only != input_only || previous.end - previous.start != len {
                return Err("inconsistent span");
            }
        }
    }
    if cursor != size {
        return Err("span size");
    }
    Ok(groups)
}

fn remelt_span_result(value: u64, groups: &[RemeltSpanLayout]) -> Trap<u64> {
    if value == 0 {
        return Ok(0);
    }
    let index = ((value >> 32) as usize)
        .checked_sub(1)
        .ok_or("span result")?;
    let group = groups.get(index).ok_or("span result")?;
    if value as u32 as usize > group.end - group.start {
        return Err("span result");
    }
    Ok(value)
}
