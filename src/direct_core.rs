//! Fixed-arity entry points for core-only consumers. Select only from
//! validated, self-contained functions, with no dynamic dispatch fallback.
use super::{Inst, Module, SOURCE_LIMIT, dag};

/// Emit one selected entry as a no_std Rust library. The selected function
/// is renumbered to zero and exposed as entry_0 or buffer_at_0 / buffer_0.
/// This does not export a foreign ABI or provide a panic handler.
pub fn generate_core(module: &Module, name: &str) -> Result<String, String> {
    if !module.globals.is_empty() || !module.writable.is_empty() {
        return Err("core entry requires a global-free module".into());
    }
    let id = module
        .functions
        .iter()
        .position(|f| f.name == name)
        .ok_or("unknown function")?;
    // Conversions requiring float rounding and math intrinsics need std.
    // Leave their handling to the full generator.
    for inst in module.functions[id].blocks.iter().flatten() {
        let allowed = match inst {
            Inst::Fma(..) => false,
            Inst::Unary(_, op, w, _) => match op.as_str() {
                "ctpop" | "ctlz" | "cttz" | "bitreverse" => true,
                "bswap" => w % 16 == 0,
                "fneg" => matches!(w, 32 | 64),
                _ => false,
            },
            Inst::Cast(_, op, ..) => matches!(op.as_str(), "sext" | "trunc" | "zext"),
            _ => true,
        };
        if !allowed {
            return Err("arithmetic operation unavailable in core entry".into());
        }
    }
    let mut out = String::from(
        "#![no_std]\n#![forbid(unsafe_code)]\n#![allow(dead_code,unused_mut,unused_variables,unused_assignments)]\n",
    );
    dag::emit_selected(&mut out, module, id)?;
    let runtime = include_str!("runtime.rs");
    out.push_str(before(runtime, "pub(crate) struct Machine")?);
    out.push_str(before(
        from(runtime, "pub(crate) fn mask(")?,
        "pub(crate) fn cast(",
    )?);
    out.push_str(
        &before(from(runtime, "fn float_op<T>(")?, "pub(crate) fn fma(")?
            .replace("std::ops::", "core::ops::"),
    );
    if out.len() > SOURCE_LIMIT {
        return Err("generated source size limit".into());
    }
    Ok(out)
}

// Only slice trusted, statically included runtime files. Never cut a
// generated Rust program based on names or other guest-controlled text.
fn before<'a>(text: &'a str, marker: &str) -> Result<&'a str, String> {
    text.split_once(marker)
        .map(|(s, _)| s)
        .ok_or_else(|| "missing core runtime section".into())
}

fn from<'a>(text: &'a str, marker: &str) -> Result<&'a str, String> {
    text.find(marker)
        .map(|i| &text[i..])
        .ok_or_else(|| "missing core runtime section".into())
}

pub(super) fn push_views(out: &mut String) -> Result<(), String> {
    let views = include_str!("borrowed.rs").replace("\r\n", "\n");
    out.push_str(before(&views, "#[inline(always)]\nfn direct_buffer(")?);
    out.push_str(before(
        from(&views, "#[inline(always)]\nfn view_positioned<")?,
        "#[inline(always)]\nfn view_region<",
    )?);
    out.push_str(from(
        &include_str!("buffer_position.rs").replace("\r\n", "\n"),
        "#[inline(always)]\nfn position_buffer(",
    )?);
    Ok(())
}
