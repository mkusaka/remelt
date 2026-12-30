"""Extract the guest decimal digit and exponent scanners for Verus."""
from pathlib import Path
import re

source = Path("src/runtime.rs").read_text()
def extract(name):
    [body] = re.findall(r"fn decimal_" + name + r"\(bytes: &\[u8\], \w+: usize\) -> usize (\{.*?\n\})", source, re.S)
    return body

# Project the enumerated slice suffix and early return onto an indexed while.
# When the digit predicate first fails, both versions yield that index.
# Exhausting the range leaves i equal to the final bytes.len() expression.
digits = extract("digits")
if digits != """{
    for (i, byte) in bytes.iter().enumerate().skip(start) {
        if !byte.is_ascii_digit() {
            return i;
        }
    }
    bytes.len()
}""":
    raise SystemExit("Review decimal digit loop")
digits = """{
    let mut i = start;
    while i < bytes.len() && b'0' <= bytes[i] && bytes[i] <= b'9' """ + """
        invariant start <= i <= bytes.len(),
            forall|j: int| start <= j < i ==> 48 <= #[trigger] bytes@[j] <= 57,
        decreases bytes.len() - i
    {
        i += 1;
    }
    i
}"""
print("""
#![forbid(unsafe_code)]
use vstd::prelude::*;
verus! {
spec fn maximal(s: Seq<u8>, start: int, end: int) -> bool {
    start <= end <= s.len() &&
    (forall|j: int| start <= j < end ==> 48 <= #[trigger] s[j] <= 57) &&
    (end < s.len() ==> !(48 <= s[end] <= 57))
}

fn decimal_digits(bytes: &[u8], start: usize) -> (end: usize)
    requires start <= bytes.len()
    ensures maximal(bytes@, start as int, end as int),
            end == start <==> (start == bytes.len() || !(48 <= bytes@[start as int] <= 57)),
""" + digits + """

fn decimal_exponent(bytes: &[u8], mark: usize) -> (end: usize)
    requires mark <= bytes.len()
    ensures mark <= end <= bytes.len(),
        ({
          let s = bytes@;
          let m = mark as int;
          let is_exp = m < s.len() && (s[m] == 101 || s[m] == 69);
          let signed = m+1 < s.len() && (s[m+1] == 43 || s[m+1] == 45);
          let start = if signed { m+2 } else { m+1 };
          if is_exp && start < s.len() && 48 <= s[start] <= 57 {
              end > start && maximal(s, start, end as int)
          } else { end == mark }
        }),
""" + extract("exponent") + """
}
fn main() {}
""")
