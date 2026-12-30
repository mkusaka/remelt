//! Checked, by-value C interface. Rust identifiers use IDs only. The C
//! header and rename table use validated names with a fixed prefix.
use remelt::{
    Module,
    parser::{AbiScalar, abi_signatures},
};
use std::{fmt::Write, fs, path::Path};

#[path = "abi_host.rs"]
mod host;

const BUILD: &str = include_str!("build_abi.py");

fn types(s: AbiScalar) -> (&'static str, &'static str) {
    match s {
        AbiScalar::Integer(1..=8) => ("u8", "uint8_t"),
        AbiScalar::Integer(9..=16) => ("u16", "uint16_t"),
        AbiScalar::Integer(17..=32) => ("u32", "uint32_t"),
        AbiScalar::Integer(33..=64) | AbiScalar::RegionOffset => ("u64", "uint64_t"),
        AbiScalar::Float(32) => ("f32", "float"),
        AbiScalar::Float(64) => ("f64", "double"),
        AbiScalar::Void => ("()", "void"),
        _ => unreachable!("validated scalar type"),
    }
}

fn signature_word(out: &mut String, scalar: AbiScalar) {
    match scalar {
        AbiScalar::Void => out.push_str(" v"),
        AbiScalar::RegionOffset => out.push_str(" p"),
        AbiScalar::Float(width) => write!(out, " f{width}").unwrap(),
        AbiScalar::Integer(width) => write!(out, " i{width}").unwrap(),
    }
}

pub fn emit(dir: &Path, ir: &str, module: &Module, mut rust: String) -> Result<(), String> {
    let signatures = abi_signatures(ir)?;
    let records = remelt::parser::abi_record_arguments(ir)?;
    // Synthesized library helpers may follow the original definitions.
    if signatures.len() > module.functions.len() {
        return Err("C ABI signature inventory mismatch".into());
    }
    let mut header = String::from(
        "#ifndef REMELT_H\n#define REMELT_H\n#include <stdint.h>\n#ifdef __cplusplus\nextern \"C\" {\n#endif\n\
         enum { REMELT_OK = 0, REMELT_OUT_OF_FUEL = 1, REMELT_TRAP = 2 };\n",
    );
    let mut host_header = String::from(
        r#"#ifndef REMELT_HOST_H
#define REMELT_HOST_H
#include "remelt.h"
#include <stddef.h>
#ifdef __cplusplus
extern "C" {
#endif
"#,
    );
    let mut symbols = String::new();
    let mut inventory = String::new();
    let mut native = String::from(
        "#ifndef REMELT_NATIVE_H\n#define REMELT_NATIVE_H\n#include <stdint.h>\n#ifdef __cplusplus\nextern \"C\" {\n#endif\n",
    );
    let mut aliases = String::from(
        "#ifndef REMELT_ALIASES_H\n#define REMELT_ALIASES_H\n#include \"remelt_native.h\"\n",
    );
    let mut sessions = String::from(
        "#ifndef REMELT_SESSIONS_H\n#define REMELT_SESSIONS_H\n#include \"remelt.h\"\n#ifdef __cplusplus\nextern \"C\" {\n#endif\n",
    );
    rust.push('\n');
    rust.push_str(include_str!("abi_atomic.rs"));
    rust.push_str(include_str!("abi_handle.rs"));
    if signatures
        .iter()
        .flatten()
        .any(|sig| sig.pointers.is_empty())
    {
        rust.push_str("#[cfg(remelt_sessions)] pub mod remelt_sessions {\n");
        rust.push_str(include_str!("abi_session.rs"));
        rust.push_str("}\n");
        sessions.push_str(
            "uint64_t remelt_session_new(void);\nuint32_t remelt_session_free(uint64_t id);\n",
        );
    }
    if signatures
        .iter()
        .flatten()
        .any(|sig| !sig.pointers.is_empty())
    {
        rust.push_str(include_str!("abi_buffer.rs"));
        header.push_str(BUFFER_HEADER);
        host_header.push_str(host::HEADER);
        rust.push_str(include_str!("abi_spans.rs"));
        if rust.contains("fn region_entry(") {
            rust.push_str(include_str!("abi_span_pure.rs"));
        } else {
            rust.push_str(include_str!("abi_span_machine.rs"));
        }
        for op in ["new", "write", "read", "free", "size", "store", "load"] {
            writeln!(symbols, "{op} remelt_buffer_{op}").unwrap();
        }
    }
    if signatures.iter().flatten().any(|sig| sig.uses_region()) {
        header.push_str("/* For pointer parameters and results of remelt_region_call_* only. Zero is the first byte. */\n#define REMELT_REGION_NULL UINT64_MAX\n");
        rust.push_str(
            r#"
#[inline]
fn remelt_region_pointer(offset: u64) -> RegionArg {
    if offset == u64::MAX { RegionArg::Null } else { RegionArg::Offset(offset) }
}
"#,
        );
    }
    let ids = |prefix: &str| -> std::collections::BTreeSet<usize> {
        rust.lines()
            .filter_map(|line| line.strip_prefix(prefix)?.split_once('(')?.0.parse().ok())
            .collect()
    };
    let entries = ids("#[inline] pub fn entry_");
    let buffers = ids("#[inline] pub fn buffer_");
    for (i, signature) in signatures.into_iter().enumerate() {
        let Some(sig) = signature else { continue };
        let f = &module.functions[i];
        if sig.name != f.name || sig.args.len() + sig.pointers.len() != f.args.len() {
            return Err("C ABI signature order mismatch".into());
        }
        write!(inventory, "{}", sig.name).unwrap();
        signature_word(&mut inventory, sig.ret);
        let mut params = String::from("fuel:u64");
        let mut c_params = String::from("uint64_t fuel");
        let mut bits = String::new();
        let mut values = String::new();
        let region = sig.uses_region();
        if region {
            params.push_str(",id:u64");
            c_params.push_str(", uint64_t id");
        }
        let mut scalars = sig.args.iter().copied();
        let mut pointers = sig.pointers.iter().copied().peekable();
        for j in 0..f.args.len() {
            if pointers.next_if_eq(&j).is_some() {
                if let Some(layout) = records.get(&sig.name).and_then(|args| args.get(&j)) {
                    write!(inventory, " {layout}").unwrap();
                } else {
                    inventory.push_str(" p");
                }
                if region {
                    write!(params, ",offset{j}:u64").unwrap();
                    write!(c_params, ", uint64_t offset{j}").unwrap();
                    write!(bits, "remelt_region_pointer(offset{j}),").unwrap();
                } else {
                    params.push_str(",id:u64");
                    c_params.push_str(", uint64_t id");
                }
                continue;
            }
            let ty = scalars.next().ok_or("C ABI argument order mismatch")?;
            signature_word(&mut inventory, ty);
            let (r, c) = types(ty);
            write!(values, ",a{j}").unwrap();
            write!(params, ",a{j}:{r}").unwrap();
            write!(c_params, ", {c} a{j}").unwrap();
            let to_bits = if matches!(ty, AbiScalar::Float(_)) {
                ".to_bits()"
            } else {
                ""
            };
            if region {
                write!(bits, "RegionArg::Scalar(a{j}{to_bits} as u64),").unwrap();
            } else {
                write!(bits, "a{j}{to_bits} as u64,").unwrap();
            }
        }
        inventory.push('\n');
        let name = &sig.name;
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
        let prefix = match sig.pointers.as_slice() {
            [] => "remelt_call",
            [_] if !region => "remelt_buffer_call",
            _ => "remelt_region_call",
        };
        let call = match sig.pointers.as_slice() {
            [] if entries.contains(&i) => format!("{entry}(&[{bits}],fuel)"),
            [] => format!("run({name:?},&[{bits}],fuel)"),
            _ if matches!(sig.ret, AbiScalar::RegionOffset) => format!(
                r#"remelt_stage(id, |bytes| Some(run_with_region_pointer({name:?},bytes,&[{bits}],fuel))).unwrap_or_else(|| Err("invalid buffer".into()))"#
            ),
            [0] if buffers.contains(&i) => format!(
                r#"remelt_stage(id, |bytes| Some(buffer_{i}(bytes,&[{bits}],fuel))).unwrap_or(Err("invalid buffer"))"#
            ),
            [position] if buffers.contains(&i) => format!(
                r#"remelt_stage(id, |bytes| Some(buffer_at_{i}::<{position}>(bytes,&[{bits}],fuel))).unwrap_or(Err("invalid buffer"))"#
            ),
            [position] => format!(
                r#"remelt_stage(id, |bytes| Some(run_with_buffer_at::<{position}>({name:?},bytes,&[{bits}],fuel))).unwrap_or_else(|| Err("invalid buffer".into()))"#
            ),
            _ => format!(
                r#"remelt_stage(id, |bytes| Some(run_with_region({name:?},bytes,&[{bits}],fuel))).unwrap_or_else(|| Err("invalid buffer".into()))"#
            ),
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
        if matches!(sig.ret, AbiScalar::RegionOffset) {
            header.push_str("/* On success value is a region offset or REMELT_REGION_NULL. */\n");
        }
        writeln!(header,
            "struct remelt_result_{name} {{ uint32_t status;{c_fields} }};\nstruct remelt_result_{name} {prefix}_{name}({c_params});"
        ).unwrap();
        writeln!(symbols, "{i} {prefix}_{name}").unwrap();
        if !sig.pointers.is_empty() {
            let pair = records
                .get(name)
                .and_then(|args| args.get(&0))
                .filter(|kind| kind.starts_with("t:") && sig.pointers == [0])
                .and_then(|_| remelt::codegen::pair_span_entry(module, i));
            host::emit(&mut rust, &mut host_header, i, &sig, pair);
            if rust.len() > 32 * 1024 * 1024 {
                return Err("C ABI output too large".into());
            }
            continue;
        }
        writeln!(
            rust,
            r#"
#[cfg(remelt_sessions)]
pub extern "C" fn remelt_bridge_{i}_session(id:u64,{params})->RemeltResult{i}{{
    let (status,word) = match remelt_sessions::run(id,{name:?},&[{bits}],fuel) {{
        Ok(value) => (0,value),
        Err(e) => (if e == "out of fuel" {{1}} else {{2}},0),
    }};
    RemeltResult{i} {{status{output}}}
}}"#
        )
        .unwrap();
        writeln!(
            sessions,
            "struct remelt_result_{name} remelt_session_call_{name}(uint64_t id, {c_params});"
        )
        .unwrap();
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
    sessions.push_str("#ifdef __cplusplus\n}\n#endif\n#endif\n");
    native.push_str("#ifdef __cplusplus\n}\n#endif\n#endif\n");
    aliases.push_str("#endif\n");
    host_header.push_str("#ifdef __cplusplus\n}\n#endif\n#endif\n");
    fs::create_dir(dir).map_err(|_| "cannot create C ABI output (choose a new directory)")?;
    for (file, text) in [
        ("lib.rs", rust.as_str()),
        ("remelt.h", header.as_str()),
        ("remelt_host.h", host_header.as_str()),
        ("remelt_native.h", native.as_str()),
        ("remelt_sessions.h", sessions.as_str()),
        ("remelt_aliases.h", aliases.as_str()),
        ("exports.txt", symbols.as_str()),
        ("build.py", BUILD),
        ("bindings.py", include_str!("bindings.py")),
        ("signatures.txt", inventory.as_str()),
    ] {
        super::write_new(&dir.join(file), text)?;
    }
    Ok(())
}

const BUFFER_HEADER: &str = r#"uint64_t remelt_buffer_new(uint64_t size);
uint32_t remelt_buffer_write(uint64_t id, uint64_t offset, uint8_t value);
int32_t remelt_buffer_read(uint64_t id, uint64_t offset);
uint32_t remelt_buffer_free(uint64_t id);
uint64_t remelt_buffer_size(uint64_t id);
struct remelt_buffer_word { uint32_t status; uint64_t value; };
uint32_t remelt_buffer_store(uint64_t id, uint64_t offset, uint8_t count, uint64_t value);
struct remelt_buffer_word remelt_buffer_load(uint64_t id, uint64_t offset, uint8_t count);

/* The host array must contain at least length accessible bytes.
   Only scalar values cross into Rust. The first byte occupies bits 0..7. */
static inline uint32_t remelt_buffer_copy_in(uint64_t id, uint64_t offset,
                                             const uint8_t *src, uint64_t length) {
    uint64_t size = remelt_buffer_size(id);
    if (size == UINT64_MAX || offset > size || length > size - offset ||
        (length && !src)) return REMELT_TRAP;
    while (length) {
        uint8_t count = (uint8_t)(length < 8 ? length : 8);
        uint64_t word = 0;
        for (uint8_t i = 0; i < count; ++i) word |= (uint64_t)src[i] << (8 * i);
        if (remelt_buffer_store(id, offset, count, word) != REMELT_OK) return REMELT_TRAP;
        length -= count;
        offset += count;
        src += count;
    }
    return REMELT_OK;
}

static inline uint32_t remelt_buffer_copy_out(uint64_t id, uint64_t offset,
                                              uint8_t *dst, uint64_t length) {
    uint64_t size = remelt_buffer_size(id);
    if (size == UINT64_MAX || offset > size || length > size - offset ||
        (length && !dst)) return REMELT_TRAP;
    while (length) {
        uint8_t count = (uint8_t)(length < 8 ? length : 8);
        struct remelt_buffer_word word = remelt_buffer_load(id, offset, count);
        if (word.status != REMELT_OK) return word.status;
        for (uint8_t i = 0; i < count; ++i) dst[i] = (uint8_t)(word.value >> (8 * i));
        length -= count;
        offset += count;
        dst += count;
    }
    return REMELT_OK;
}
"#;
