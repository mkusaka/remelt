// Emit one C-only host adapter and its checked, by-value Rust bridge.
// The wire arguments are derived from the same validated signature as the
// ordinary buffer and region entry points.
use super::types;
use remelt::parser::{AbiScalar, AbiSignature};
use std::fmt::Write;

pub(super) const HEADER: &str = r#"
/* Every non-null base denotes a live array of length initialized bytes
   for this entire call. Mutable arrays must also be writable. */
struct remelt_span {
    const uint8_t *base;
    uint8_t *output;
    uint64_t length;
    uint64_t offset;
};

static inline struct remelt_span remelt_input(const void *p, uint64_t length, uint64_t offset) {
    struct remelt_span s = { (const uint8_t *)p, NULL, length, offset };
    return s;
}

static inline struct remelt_span remelt_inout(void *p, uint64_t length, uint64_t offset) {
    struct remelt_span s = { (const uint8_t *)p, (uint8_t *)p, length, offset };
    return s;
}

static inline struct remelt_span remelt_null(void) {
    return remelt_input(NULL, 0, 0);
}

struct remelt_host_pointer {
    uint32_t status;
    const uint8_t *value;
};

/* Internal wire format. Host addresses never cross this boundary. */
struct remelt_wire_span {
    uint64_t token;
    uint64_t extent;
};

static inline uint64_t remelt_stage_spans(const struct remelt_span *args,
                                          struct remelt_wire_span *wire,
                                          struct remelt_span *groups, size_t n,
                                          size_t *count) {
    uint64_t total = 0;
    *count = 0;
    for (size_t i = 0; i < n; ++i) {
        struct remelt_span s = args[i];
        if ((s.output && s.output != s.base) || s.offset > s.length) return 0;
        if (!s.base) {
            if (s.length) return 0;
            wire[i].token = 0;
            wire[i].extent = 0;
            continue;
        }
        size_t j = 0;
        for (; j < *count; ++j) {
            struct remelt_span old = groups[j];
            if (s.base == old.base) {
                if (s.length != old.length || s.output != old.output) return 0;
                break;
            }
            /* Avoid pointer subtraction or ordering across C objects. */
            uintptr_t a = (uintptr_t)s.base, b = (uintptr_t)old.base;
            if (a < b ? b - a < s.length : a - b < old.length) return 0;
        }
        if (j == *count) {
            if (s.length > UINT64_C(16777216) - total) return 0;
            groups[(*count)++] = s;
            total += s.length;
        }
        wire[i].token = (((uint64_t)j + 1) << 32) | s.offset;
        wire[i].extent = s.length | (s.output ? 0 : (UINT64_C(1) << 63));
    }
    uint64_t id = remelt_buffer_new(total);
    if (!id) return 0;
    uint64_t pos = 0;
    for (size_t i = 0; i < *count; ++i) {
        if (remelt_buffer_copy_in(id, pos, groups[i].base, groups[i].length)) {
            remelt_buffer_free(id);
            return 0;
        }
        pos += groups[i].length;
    }
    return id;
}

static inline uint32_t remelt_finish_spans(uint64_t id, uint32_t status,
                                         const struct remelt_span *groups, size_t count) {
    uint64_t pos = 0;
    for (size_t i = 0; i < count && status == REMELT_OK; ++i) {
        if (groups[i].output)
            status = remelt_buffer_copy_out(id, pos, groups[i].output, groups[i].length);
        pos += groups[i].length;
    }
    return remelt_buffer_free(id) ? (uint32_t)REMELT_TRAP : status;
}

static inline uint32_t remelt_resolve_span(uint64_t value, const struct remelt_span *groups,
                                          size_t count, const uint8_t **out) {
    if (value == 0) {
        *out = NULL;
        return REMELT_OK;
    }
    uint64_t group = value >> 32;
    uint32_t offset = (uint32_t)value;
    if (!group || group > count || offset > groups[group - 1].length) return REMELT_TRAP;
    *out = groups[group - 1].base + offset;
    return REMELT_OK;
}
"#;

pub(super) fn emit(
    rust: &mut String,
    header: &mut String,
    i: usize,
    sig: &AbiSignature,
    pair: Option<(usize, String)>,
) {
    let name = &sig.name;
    let count = sig.pointers.len();
    let mut params = String::from("fuel:u64,id:u64");
    let mut wire = String::from("uint64_t fuel, uint64_t id");
    let mut host = String::from("uint64_t fuel");
    let mut call = String::from("fuel, id");
    let mut forward = String::from("fuel");
    let mut bits = String::new();
    let mut spans = String::new();
    let mut array = String::new();
    let mut index = 0;
    for j in 0..count + sig.args.len() {
        if sig.pointers.get(index) == Some(&j) {
            write!(params, ",s{j}:RemeltWireSpan").unwrap();
            write!(wire, ", struct remelt_wire_span s{j}").unwrap();
            write!(host, ", struct remelt_span s{j}").unwrap();
            write!(forward, ", s{j}").unwrap();
            write!(call, ", wire[{index}]").unwrap();
            write!(array, "s{j},").unwrap();
            write!(bits, "s{j}.token,").unwrap();
            write!(spans, "s{j},").unwrap();
            index += 1;
        } else {
            let ty = sig.args[j - index];
            let (r, c) = types(ty);
            write!(params, ",a{j}:{r}").unwrap();
            write!(wire, ", {c} a{j}").unwrap();
            write!(host, ", {c} a{j}").unwrap();
            write!(forward, ", a{j}").unwrap();
            write!(call, ", a{j}").unwrap();
            let convert = if matches!(ty, AbiScalar::Float(_)) {
                ".to_bits()"
            } else {
                ""
            };
            write!(bits, "a{j}{convert} as u64,").unwrap();
        }
    }
    let pointer = matches!(sig.ret, AbiScalar::RegionOffset);
    let output = match sig.ret {
        AbiScalar::Void => String::new(),
        AbiScalar::Float(_) => format!(",value:{}::from_bits(word as _)", types(sig.ret).0),
        _ => String::from(",value:word as _"),
    };
    let special = if let Some((size, source)) = pair {
        rust.push_str(&source);
        format!(
            r#"
        if REMELT_PAIR_FITS_{i} && s0.token == (1u64 << 32) && s0.extent == {size} && bytes.len() == {size} {{
            return Some(remelt_pair_{i}(bytes,[{bits}],fuel));
        }}"#
        )
    } else {
        String::new()
    };
    writeln!(
        rust,
        r#"
pub extern "C" fn remelt_bridge_{i}_span({params})->RemeltResult{i}{{
    let result = remelt_stage(id, |bytes| {{{special}
        Some(remelt_run_spans::<{pointer}>({name:?},bytes,&[{bits}],&[{spans}],fuel))
    }}).unwrap_or(Err("invalid buffer"));
    let (status,word) = match result {{
        Ok(value) => (0,value),
        Err("out of fuel") => (1,0),
        Err(_) => (2,0),
    }};
    RemeltResult{i} {{status{output}}}
}}"#
    )
    .unwrap();
    let result_type = if pointer {
        String::from("remelt_host_pointer")
    } else {
        format!("remelt_result_{name}")
    };
    let zero = if matches!(sig.ret, AbiScalar::Void) {
        ""
    } else {
        ", 0"
    };
    // Pointer profiles can select one of several input groups. Preserve
    // its identity until the token is checked, before any host copy-out.
    let scoped = pointer && count > 1;
    let (helper, extra) = if scoped {
        ("remelt_host_origin", "const struct remelt_span *origin, ")
    } else {
        ("remelt_host_call", "")
    };
    writeln!(
        header,
        r#"
struct remelt_result_{name} remelt_span_call_{name}({wire});
static inline struct {result_type} {helper}_{name}({extra}{host}) {{
    struct remelt_span inputs[{count}] = {{ {array} }};
    struct remelt_span groups[{count}];
    struct remelt_wire_span wire[{count}];
    struct {result_type} result = {{ REMELT_TRAP{zero} }};
    size_t count;
    uint64_t id = remelt_stage_spans(inputs, wire, groups, {count}, &count);
    if (!id) return result;
    struct remelt_result_{name} raw = remelt_span_call_{name}({call});"#
    )
    .unwrap();
    if pointer {
        header.push_str(
            r#"    if (raw.status == REMELT_OK)
        raw.status = remelt_resolve_span(raw.value, groups, count, &result.value);
"#,
        );
    }
    if scoped {
        header.push_str(
            r#"    if (raw.status == REMELT_OK && raw.value && origin &&
        groups[(raw.value >> 32) - 1].base != origin->base)
        raw.status = REMELT_TRAP;
"#,
        );
    }
    header.push_str("    result.status = remelt_finish_spans(id, raw.status, groups, count);\n");
    if pointer {
        header.push_str("    if (result.status != REMELT_OK) result.value = NULL;\n");
    } else if !matches!(sig.ret, AbiScalar::Void) {
        header.push_str("    if (result.status == REMELT_OK) result.value = raw.value;\n");
    }
    header.push_str("    return result;\n}\n");
    if scoped {
        writeln!(
            header,
            r#"static inline struct {result_type} remelt_host_call_{name}({host}) {{
    return {helper}_{name}(NULL, {forward});
}}"#
        )
        .unwrap();
    }
}
