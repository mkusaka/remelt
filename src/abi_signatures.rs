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

/// Record the original byval and sret positions separately from the checked
/// span ABI. Only dense, flat numeric records can be reconstructed from C.
pub fn abi_record_arguments(
    input: &str,
) -> Result<BTreeMap<String, BTreeMap<usize, String>>, String> {
    let mut records = BTreeMap::new();
    let lines = || input.lines().map(|s| strip_comment(s).trim());
    for line in lines().filter(|s| s.starts_with('%')) {
        let mut c = Cursor(line);
        let Ok(name) = c.name('%') else { continue };
        if !(c.take("=") && c.take("type") && c.take("{")) {
            continue;
        }
        let mut fields = Vec::new();
        let mut bytes = 0usize;
        let mut align = 1;
        while let Ok(ty) = c.ty() {
            let word = match ty {
                Ty::Int(w @ (8 | 16 | 32 | 64)) => format!("i{w}"),
                Ty::Float(w) => format!("f{w}"),
                _ => break,
            };
            let width = ty.bytes()?;
            if !bytes.is_multiple_of(width) {
                break;
            }
            bytes += width;
            align = align.max(width);
            fields.push(word);
            if c.take("}") {
                if bytes.is_multiple_of(align) {
                    records.insert(name, fields.join(","));
                }
                break;
            }
            if !c.take(",") {
                break;
            }
        }
    }
    let mut functions = BTreeMap::new();
    for line in lines().filter(|s| s.starts_with("define ")) {
        let sig = header(line)?;
        let mut args = BTreeMap::new();
        if let Some(pair) = sig.pair {
            let [a, b] = pair.map(|ty| match ty {
                Ty::Int(w) => format!("i{w}"),
                Ty::Float(w) => format!("f{w}"),
                _ => "opaque".to_owned(),
            });
            args.insert(0, format!("t:{a},{b}"));
        }
        for (i, passing) in sig.passing.iter().enumerate() {
            let (kind, name) = match passing {
                Some(RecordPassing::ByValue(name)) => ("b", name),
                Some(RecordPassing::ReturnSlot(name)) => ("s", name),
                None => continue,
            };
            let layout = records.get(name).map_or("opaque", String::as_str);
            args.insert(i, format!("{kind}:{layout}"));
        }
        if !args.is_empty() {
            functions.insert(sig.name.to_owned(), args);
        }
    }
    Ok(functions)
}
