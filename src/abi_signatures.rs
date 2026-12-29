// Preserve scalar type information which the ordinary lowering erases to bit widths.
#[derive(Clone, Copy)]
pub enum AbiScalar {
    Void,
    /// Checked offset or null, allowed only for results of region calls.
    RegionOffset,
    Integer(u32),
    Float(u32),
}

impl AbiScalar {
    fn from_ir(ty: Ty) -> Option<Self> {
        match ty {
            Ty::Ptr | Ty::Addr1 => None,
            Ty::Void => Some(Self::Void),
            Ty::Int(w) => Some(Self::Integer(w)),
            Ty::Float(w) => Some(Self::Float(w)),
        }
    }
}

pub struct AbiSignature {
    pub name: String,
    /// Argument positions of default-address-space pointers, in declaration order.
    pub pointers: Vec<usize>,
    /// Non-pointer arguments in declaration order.
    pub args: Vec<AbiScalar>,
    pub ret: AbiScalar,
}

impl AbiSignature {
    pub fn uses_region(&self) -> bool {
        self.pointers.len() > 1 || matches!(self.ret, AbiScalar::RegionOffset)
    }
}

/// Re-read signatures from the same validated text used for lowering.
/// Each element corresponds to one definition, including non-exported functions.
pub fn abi_signatures(input: &str) -> Result<Vec<Option<AbiSignature>>, String> {
    let mut exports = Vec::new();
    for line in input.lines().map(|s| strip_comment(s).trim()) {
        if !line.starts_with("define ") {
            continue;
        }
        let sig = header(line)?;
        let modifiers = line.split_once('@').ok_or("missing function name")?.0;
        let export = || {
            if sig.fast
                || sig.variadic
                || modifiers.split_ascii_whitespace().any(|m| {
                    matches!(
                        m,
                        "internal" | "private" | "hidden" | "available_externally"
                    )
                })
                || !sig
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return None;
            }
            let mut pointers = Vec::new();
            let mut args = Vec::new();
            for (index, (_, ty)) in sig.args.iter().enumerate() {
                match ty {
                    Ty::Ptr => pointers.push(index),
                    _ => args.push(AbiScalar::from_ir(*ty)?),
                }
            }
            let ret = match sig.ret {
                Ty::Ptr if !pointers.is_empty() => AbiScalar::RegionOffset,
                ty => AbiScalar::from_ir(ty)?,
            };
            Some(AbiSignature {
                pointers,
                name: sig.name.into(),
                args,
                ret,
            })
        };
        exports.push(export());
    }
    Ok(exports)
}
