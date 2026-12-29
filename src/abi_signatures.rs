// Preserve scalar type information which the ordinary lowering erases to bit widths.
#[derive(Clone, Copy)]
pub enum AbiScalar {
    Void,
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
    pub buffer: Option<usize>,
    pub args: Vec<AbiScalar>,
    pub ret: AbiScalar,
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
            let buffer = sig.args.iter().position(|(_, t)| matches!(t, Ty::Ptr));
            Some(AbiSignature {
                buffer,
                name: sig.name.into(),
                args: sig
                    .args
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| Some(*i) != buffer)
                    .map(|(_, (_, t))| AbiScalar::from_ir(*t))
                    .collect::<Option<_>>()?,
                ret: AbiScalar::from_ir(sig.ret)?,
            })
        };
        exports.push(export());
    }
    Ok(exports)
}
