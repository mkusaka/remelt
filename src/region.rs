/// One argument in original signature order. Offsets refer to the same
/// fresh guest allocation and may alias. One-past is valid to form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionArg {
    Scalar(u64),
    Offset(u64),
    Null,
}

impl RegionArg {
    fn resolve(self, base: u64, size: u64) -> Result<u64, &'static str> {
        match self {
            Self::Scalar(value) => Ok(value),
            Self::Null => Ok(0),
            Self::Offset(offset) if offset <= size && offset <= u64::from(u32::MAX) => {
                Ok(base | offset)
            }
            Self::Offset(_) => Err("region offset"),
        }
    }
}

fn region_words(
    args: &[RegionArg],
    base: u64,
    size: u64,
    invoke: impl FnOnce(&[u64]) -> Result<u64, &'static str>,
) -> Result<u64, &'static str> {
    if args.len() > 65536 {
        return Err("argument count");
    }
    let mut inline = [0; 16];
    let mut spill;
    let words = if let Some(short) = inline.get_mut(..args.len()) {
        short
    } else {
        spill = vec![0; args.len()];
        &mut spill[..]
    };
    for (slot, arg) in words.iter_mut().zip(args) {
        *slot = arg.resolve(base, size)?;
    }
    invoke(words)
}

// The result must belong to the staged allocation. Check it before
// committing any writes. The null sentinel cannot denote a valid offset.
fn region_result(value: u64, base: u64, size: u64) -> Result<u64, &'static str> {
    if value == 0 {
        return Ok(u64::MAX);
    }
    let offset = value & u64::from(u32::MAX);
    if value >> 32 != base >> 32 || offset > size {
        return Err("region result");
    }
    Ok(offset)
}
