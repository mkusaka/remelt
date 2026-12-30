// A checked span with one exact output record can execute the same scalar
// instructions without materializing a machine frame or staging guest storage.
use super::{Inst, Module, Val, expr, scalar};
use std::fmt::Write;

/// Emit a specialization only for the canonical two-field store sequence.
/// The driver additionally checks the record signature and wire descriptor.
pub fn pair_span_entry(module: &Module, id: usize) -> Option<(usize, String)> {
    use Inst::*;
    use Val::{Imm, Reg};
    let f = module.functions.get(id)?;
    let [block] = f.blocks.as_slice() else {
        return None;
    };
    let [
        prefix @ ..,
        Gep(address, Reg(0), 1, 64, Imm(offset)),
        Store(left, a, Reg(0)),
        Store(right, b, Reg(second)),
        Ret(None),
    ] = block.as_slice()
    else {
        return None;
    };
    if address != second
        || f.regs > 64
        || f.args.first() != Some(&64)
        || f.variadic
        || f.ret != 0
        || block.len() > 64
        || !matches!(left, 8 | 16 | 32 | 64)
        || !matches!(right, 8 | 16 | 32 | 64)
    {
        return None;
    }
    let first = (*left / 8) as usize;
    let last = (*right / 8) as usize;
    let start = first.next_multiple_of(last);
    if *offset != start as u64 {
        return None;
    }
    let end = start + last;
    let size = end.next_multiple_of(first.max(last));
    let globals = module
        .globals
        .iter()
        .chain(&module.writable)
        .map(Vec::len)
        .sum::<usize>();
    let count = module.globals.len() + module.writable.len();
    let charge = size + globals + block.len();
    let regs = f.regs;
    let arity = f.args.len();
    let mut body = format!(
        r#"
fn remelt_pair_{id}(bytes:&mut [u8], args:[u64;{arity}], fuel:u64) -> Trap<u64> {{
    // Match input transfer, global initialization and the entire entry block.
    let left = fuel.checked_sub({charge}).ok_or("out of fuel")?;
    let mut r = [0u64;{regs}];
"#
    );
    for (index, width) in f.args.iter().enumerate() {
        writeln!(body, "r[{index}] = args[{index}] & mask({width});").ok()?;
    }
    for inst in prefix {
        match inst {
            Nop | Fma(..) | Unary(..) | Bin(..) | Cmp(..) | Cast(..) | Select(..) => {
                scalar(&mut body, inst).ok()?
            }
            _ => return None,
        }
    }
    // The exact token and natural layout guarantee a valid in-bounds GEP.
    // Store only after the output transfer charge succeeds. Keep padding intact.
    writeln!(
        body,
        r#"
    r[{address}] = args[0] + {start};
    left.checked_sub({size}).ok_or("out of fuel")?;
    bytes[..{first}].copy_from_slice(&{a}.to_le_bytes()[..{first}]);
    bytes[{start}..{end}].copy_from_slice(&{b}.to_le_bytes()[..{last}]);
    Ok(0)
}}
"#,
        a = expr(*a),
        b = expr(*b)
    )
    .ok()?;
    // Fall back if global installation might fail before executing the block.
    let guard = format!(
        "{count} < ALLOCATION_LIMIT && {} <= MEMORY_LIMIT",
        size + globals
    );
    Some((
        size,
        format!("{body}\nconst REMELT_PAIR_FITS_{id}: bool = {guard};\n"),
    ))
}
