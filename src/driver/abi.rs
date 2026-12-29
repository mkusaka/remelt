//! Checked, by-value C interface. Rust identifiers use IDs only. The C
//! header and rename table use validated names with a fixed prefix.
use remelt::{
    Module,
    parser::{AbiScalar, abi_signatures},
};
use std::{fmt::Write, fs, path::Path};

const BUILD: &str = include_str!("build_abi.py");

fn types(s: AbiScalar) -> (&'static str, &'static str) {
    match s {
        AbiScalar::Integer(1..=8) => ("u8", "uint8_t"),
        AbiScalar::Integer(9..=16) => ("u16", "uint16_t"),
        AbiScalar::Integer(17..=32) => ("u32", "uint32_t"),
        AbiScalar::Integer(33..=64) => ("u64", "uint64_t"),
        AbiScalar::Float(32) => ("f32", "float"),
        AbiScalar::Float(64) => ("f64", "double"),
        AbiScalar::Void => ("()", "void"),
        _ => unreachable!("validated scalar type"),
    }
}

pub fn emit(dir: &Path, ir: &str, module: &Module, mut rust: String) -> Result<(), String> {
    let signatures = abi_signatures(ir)?;
    // Synthesized library helpers may follow the original definitions.
    if signatures.len() > module.functions.len() {
        return Err("C ABI signature inventory mismatch".into());
    }
    let mut header = String::from(
        "#ifndef REMELT_H\n#define REMELT_H\n#include <stdint.h>\n#ifdef __cplusplus\nextern \"C\" {\n#endif\n\
         enum { REMELT_OK = 0, REMELT_OUT_OF_FUEL = 1, REMELT_TRAP = 2 };\n",
    );
    let mut symbols = String::new();
    let mut native = String::from(
        "#ifndef REMELT_NATIVE_H\n#define REMELT_NATIVE_H\n#include <stdint.h>\n#ifdef __cplusplus\nextern \"C\" {\n#endif\n",
    );
    let mut aliases = String::from(
        "#ifndef REMELT_ALIASES_H\n#define REMELT_ALIASES_H\n#include \"remelt_native.h\"\n",
    );
    if signatures.iter().flatten().any(|sig| sig.buffer) {
        rust.push('\n');
        rust.push_str(include_str!("abi_atomic.rs"));
        rust.push_str(include_str!("abi_buffer.rs"));
        header.push_str("uint64_t remelt_buffer_new(uint64_t size);\nuint32_t remelt_buffer_write(uint64_t id, uint64_t offset, uint8_t value);\nint32_t remelt_buffer_read(uint64_t id, uint64_t offset);\nuint32_t remelt_buffer_free(uint64_t id);\n");
        for op in ["new", "write", "read", "free"] {
            writeln!(symbols, "{op} remelt_buffer_{op}").unwrap();
        }
    }
    let entries: std::collections::BTreeSet<usize> = rust
        .lines()
        .filter_map(|line| {
            line.strip_prefix("#[inline] pub fn entry_")?
                .split_once('(')?
                .0
                .parse()
                .ok()
        })
        .collect();
    for (i, signature) in signatures.into_iter().enumerate() {
        let Some(sig) = signature else { continue };
        let f = &module.functions[i];
        if sig.name != f.name || sig.args.len() + usize::from(sig.buffer) != f.args.len() {
            return Err("C ABI signature order mismatch".into());
        }
        let mut params = String::from("fuel:u64");
        let mut c_params = String::from("uint64_t fuel");
        if sig.buffer {
            params.push_str(",id:u64");
            c_params.push_str(", uint64_t id");
        }
        let mut bits = String::new();
        let mut values = String::new();
        for (j, &ty) in sig.args.iter().enumerate() {
            let (r, c) = types(ty);
            write!(values, ",a{j}").unwrap();
            write!(params, ",a{j}:{r}").unwrap();
            write!(c_params, ", {c} a{j}").unwrap();
            let to_bits = if matches!(ty, AbiScalar::Float(_)) {
                ".to_bits()"
            } else {
                ""
            };
            write!(bits, "a{j}{to_bits} as u64,").unwrap();
        }
        let name = sig.name;
        let mut fields = String::new();
        let mut c_fields = String::new();
        let mut output = String::new();
        if !matches!(sig.ret, AbiScalar::Void) {
            let (r, c) = types(sig.ret);
            fields = format!(",value:{r}");
            c_fields = format!(" {c} value;");
            output = match sig.ret {
                AbiScalar::Float(_) => format!(",value:{r}::from_bits(word as _)"),
                _ => format!(",value:word as {r}"),
            };
        }
        let entry = format!("entry_{i}");
        let prefix = if sig.buffer {
            "remelt_buffer_call"
        } else {
            "remelt_call"
        };
        let call = if sig.buffer {
            format!(
                r#"remelt_stage(id, |bytes| Some(run_with_buffer({name:?},bytes,&[{bits}],fuel))).unwrap_or_else(|| Err("invalid buffer".into()))"#
            )
        } else if entries.contains(&i) {
            format!("{entry}(&[{bits}],fuel)")
        } else {
            format!("run({name:?},&[{bits}],fuel)")
        };
        writeln!(
            rust,
            r#"
#[repr(C)]
pub struct RemeltResult{i} {{status:u32{fields}}}
pub extern "C" fn remelt_bridge_{i}_export({params})->RemeltResult{i}{{
    let (status,word) = match {call} {{
        Ok(value) => (0,value),
        Err(e) => (if e == "out of fuel" {{1}} else {{2}},0),
    }};
    RemeltResult{i} {{status{output}}}
}}"#
        )
        .unwrap();
        writeln!(header,
            "struct remelt_result_{name} {{ uint32_t status;{c_fields} }};\nstruct remelt_result_{name} {prefix}_{name}({c_params});"
        ).unwrap();
        writeln!(symbols, "{i} {prefix}_{name}").unwrap();
        if sig.buffer {
            if rust.len() > 32 * 1024 * 1024 {
                return Err("C ABI output too large".into());
            }
            continue;
        }
        let (r, c) = types(sig.ret);
        let native_params = params.strip_prefix("fuel:u64,").unwrap_or("");
        let c_native_params = c_params.strip_prefix("uint64_t fuel, ").unwrap_or("void");
        let return_value = if matches!(sig.ret, AbiScalar::Void) {
            "()"
        } else {
            "result.value"
        };
        writeln!(
            rust,
            r#"
#[cfg(remelt_native)]
pub extern "C" fn remelt_bridge_{i}_native({native_params})->{r}{{
    let result = remelt_bridge_{i}_export(1_000_000{values});
    if result.status != 0 {{ std::process::abort(); }}
    {return_value}
}}"#
        )
        .unwrap();
        writeln!(native, "{c} remelt_native_{name}({c_native_params});").unwrap();
        // Map only a name explicitly requested by a consumer. IR names
        // never become macro names themselves or unprefixed link symbols.
        writeln!(aliases, "#define REMELT_SYMBOL_{name} remelt_native_{name}").unwrap();
        if rust.len() > 32 * 1024 * 1024 {
            return Err("C ABI output too large".into());
        }
    }
    if symbols.is_empty() {
        return Err("no eligible public C ABI functions".into());
    }
    header.push_str("#ifdef __cplusplus\n}\n#endif\n#endif\n");
    native.push_str("#ifdef __cplusplus\n}\n#endif\n#endif\n");
    aliases.push_str("#endif\n");
    fs::create_dir(dir).map_err(|_| "cannot create C ABI output (choose a new directory)")?;
    for (file, text) in [
        ("lib.rs", rust.as_str()),
        ("remelt.h", header.as_str()),
        ("remelt_native.h", native.as_str()),
        ("remelt_aliases.h", aliases.as_str()),
        ("exports.txt", symbols.as_str()),
        ("build.py", BUILD),
    ] {
        super::write_new(&dir.join(file), text)?;
    }
    Ok(())
}
