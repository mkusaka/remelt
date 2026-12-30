"""Compare the runtime's raw classification with independent IEEE fields."""
from pathlib import Path
import re

runtime = Path("src/runtime.rs").read_text()
[body] = re.findall(r"fn fpclass\(x: u64, w: u32, classes: u64\) -> bool (\{.*?\n\})", runtime, re.S)
if runtime.count('"is.fpclass" if matches!(w, 32 | 64) => fpclass(a, w, b),') != 1:
    raise SystemExit("Review fpclass dispatch")

print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;
verus! {
""")
for width, frac, exp in [(32, 23, 8), (64, 52, 11)]:
    # Signaling and quiet NaNs are independent of the sign bit.
    spec = f"""let neg = ((x >> {width-1}) & 1) == 1;
        let exponent = (x >> {frac}) & {(1<<exp)-1};
        let fraction = x & {(1<<frac)-1};
        let quiet = ((x >> {frac-1}) & 1) == 1;
        let bit = if exponent == {(1<<exp)-1} {{
            if fraction != 0 {{
                if quiet {{ 1u64 }} else {{ 0u64 }}
            }} else if neg {{ 2u64 }} else {{ 9u64 }}
        }} else if exponent == 0 {{
            if fraction == 0 {{
                if neg {{ 5u64 }} else {{ 6u64 }}
            }} else if neg {{ 4u64 }} else {{ 7u64 }}
        }} else if neg {{ 3u64 }} else {{ 8u64 }};
        ((classes >> bit) & 1) != 0"""
    executable = body.replace("(sign - 1)", "((sign - 1) as u64)")
    print(f"""
proof fn classification{width}(x: u64, classes: u64)
{{
    assert(({{
        let w = {width}u32;
        {executable}
    }}) == ({{
        {spec}
    }})) by(bit_vector);
}}
""")
print("}\nfn main() {}")
