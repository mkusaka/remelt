#!/usr/bin/env bash
# Consume a trusted Linux candidate from outside the source tree.
set -euo pipefail
umask 077
if (( $# != 1 )); then
    echo "Usage: bash scripts/consumer-check.sh CANDIDATE_DIR" >&2
    exit 2
fi
candidate=$(realpath "$1")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
cp "$candidate/remelt.tar.gz" "$candidate/SHA256SUMS" .
python3 - <<'PY'
from pathlib import Path
import hashlib
import tarfile

archive = Path("remelt.tar.gz")
digest = hashlib.sha256(archive.read_bytes()).hexdigest()
if Path("SHA256SUMS").read_bytes() != f"{digest}  remelt.tar.gz\n".encode():
    raise SystemExit("Candidate digest mismatch")
expected = {"remelt/LICENSE", "remelt/SECURITY.md", "remelt/VERSION", "remelt/remelt"}
with tarfile.open(archive, "r:gz") as package:
    for member in package:
        if member.name not in expected or not member.isfile():
            raise SystemExit("Unexpected archive member")
        expected.remove(member.name)
        package.extract(member, filter="data")
    if expected:
        raise SystemExit("Missing archive member")
print(f"Verified archive SHA-256 {digest}")
PY
cli="$work/remelt/remelt"
"$cli" --version | cmp - remelt/VERSION
readelf -p .comment "$cli" | grep -q 'mold '
cat > api.ll <<'IR'
define i8 @difference(i8 %x, i8 %y) {
entry:
  %bigger = icmp ugt i8 %x, %y
  br i1 %bigger, label %left, label %right
left:
  %a = sub i8 %x, %y
  ret i8 %a
right:
  %b = sub i8 %y, %x
  ret i8 %b
}
define i8 @rewrite(ptr %data, i64 %len, i8 %key) {
entry:
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %next, %body ]
  %sum = phi i8 [ 0, %entry ], [ %added, %body ]
  %done = icmp eq i64 %i, %len
  br i1 %done, label %end, label %body
body:
  %p = getelementptr i8, ptr %data, i64 %i
  %old = load i8, ptr %p
  %new = xor i8 %old, %key
  store i8 %new, ptr %p
  %added = add i8 %sum, %new
  %next = add i64 %i, 1
  br label %loop
end:
  ret i8 %sum
}
IR
"$cli" check api.ll
test "$("$cli" run api.ll -- difference 256 255)" = 255
"$cli" emit api.ll --opt --emit crate -o generated
"$cli" emit api.ll --opt --check-output generated/src/lib.rs
if "$cli" emit api.ll --opt --emit crate -o generated 2>/dev/null; then
    echo "Existing package was accepted as a new destination" >&2
    exit 1
fi
"$cli" emit api.ll --opt --check-output generated/src/lib.rs
mkdir -p consumer/src
cd consumer
cat > Cargo.toml <<'TOML'
[package]
name = "external_consumer"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
remelt_generated = { path = "../generated" }

[workspace]
TOML
cat > src/main.rs <<'RS'
#![forbid(unsafe_code)]
use remelt_generated::{NAME_0, entry_0, run, run_with_buffer};
fn main() {
    assert_eq!(NAME_0, "difference");
    for x in 0..=255u8 {
        for y in 0..=255u8 {
            let args = [u64::from(x) | 256, u64::from(y) | 512];
            let answer = u64::from(x.abs_diff(y));
            assert_eq!(entry_0(&args, 4), Ok(answer));
            assert_eq!(run(NAME_0, &args, 4), Ok(answer));
        }
    }
    assert_eq!(entry_0(&[1,2], 3), Err("out of fuel"));
    for n in [0usize, 1, 2, 15, 16, 255, 256, 1024] {
        for key in [0u8, 1, 42, 128, 255] {
            let original: Vec<_> = (0..n).map(|i| i as u8).collect();
            let mut data = original.clone();
            let args = [n as u64, u64::from(key)];
            let cost = 6 + 13*n as u64;
            assert_eq!(run_with_buffer("rewrite", &mut data, &args, cost-1),
                       Err("out of fuel".into()));
            assert_eq!(data, original);
            let expected: Vec<_> = original.iter().map(|x| x ^ key).collect();
            let sum = expected.iter().copied().fold(0u8, u8::wrapping_add);
            assert_eq!(run_with_buffer("rewrite", &mut data, &args, cost), Ok(sum.into()));
            assert_eq!(data, expected);
        }
    }
    println!("External consumer passed 65536 scalar pairs and 40 buffer cases");
}
RS
unset CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_TARGET
export CARGO_HOME="$work/cargo-home" CARGO_TARGET_DIR="$work/target"
export RUSTFLAGS="-C link-arg=-fuse-ld=mold"
cargo generate-lockfile --offline
cargo build --quiet --release --offline --locked
readelf -p .comment "$CARGO_TARGET_DIR/release/external_consumer" | grep -q 'mold '
"$CARGO_TARGET_DIR/release/external_consumer"

# Use the extracted CLI's embedded emitter and builder. No repository sources
# or host-side Rust glue are available to this downstream C application.
cd "$work"
cat api.ll > calls.ll
cat >> calls.ll <<'IR'
@counter = internal global i32 7, align 4
define i32 @advance(i32 %delta) {
entry:
  %old = load i32, ptr @counter, align 4
  %new = add i32 %old, %delta
  store i32 %new, ptr @counter, align 4
  ret i32 %new
}
IR
"$cli" emit calls.ll --opt --emit c-abi -o c-package
python3 c-package/build.py --sessions --native
cat > host.c <<'C'
#include "remelt_sessions.h"
#include "remelt_aliases.h"
#include <assert.h>
#include <stdio.h>

int main(void) {
    uint8_t (*diff)(uint8_t, uint8_t) = REMELT_SYMBOL_difference;
    for (unsigned x = 0; x < 256; ++x) {
        for (unsigned y = 0; y < 256; ++y) {
            unsigned expected = x > y ? x - y : y - x;
            struct remelt_result_difference r = remelt_call_difference(100, x, y);
            assert(r.status == REMELT_OK && r.value == expected);
            assert(diff(x, y) == expected);
        }
    }
    uint64_t id = remelt_session_new();
    uint64_t buf = remelt_buffer_new(17);
    assert(id && buf && id != buf);
    assert(remelt_session_call_advance(id, 100, 5).value == 12);
    assert(remelt_session_call_advance(id, 100, 1).value == 13);
    assert(remelt_session_call_advance(buf, 100, 1).status == REMELT_TRAP);
    assert(remelt_call_advance(100, 1).value == 8 && remelt_native_advance(1) == 8);
    assert(remelt_session_call_advance(id, 0, 1).status == REMELT_OUT_OF_FUEL);
    assert(remelt_session_call_advance(id, 100, 1).status == REMELT_TRAP);
    assert(remelt_session_free(id) == REMELT_OK);
    assert(remelt_session_free(id) == REMELT_TRAP);

    uint8_t src[17], dst[17], sum = 0;
    for (unsigned i = 0; i < sizeof src; ++i) {
        src[i] = (uint8_t)(17 * i);
        sum += src[i] ^ 0xa5;
    }
    assert(remelt_buffer_copy_in(buf, 0, src, sizeof src) == REMELT_OK);
    assert(remelt_buffer_call_rewrite(1000, buf, 18, 0xa5).status == REMELT_TRAP);
    assert(remelt_buffer_copy_out(buf, 0, dst, sizeof dst) == REMELT_OK);
    for (unsigned i = 0; i < sizeof src; ++i) assert(dst[i] == src[i]);
    struct remelt_result_rewrite r = remelt_buffer_call_rewrite(1000, buf, 17, 0xa5);
    assert(r.status == REMELT_OK && r.value == sum);
    assert(remelt_buffer_copy_out(buf, 0, dst, sizeof dst) == REMELT_OK);
    for (unsigned i = 0; i < sizeof src; ++i) assert(dst[i] == (src[i] ^ 0xa5));
    assert(remelt_buffer_free(buf) == REMELT_OK);
    puts("C consumer passed 65536 checked and direct pairs, sessions and buffer rollback");
}
C
clang -std=c11 -Wall -Wextra -Werror -fuse-ld=mold -Ic-package host.c \
    c-package/libremelt.a -pthread -ldl -lm -o host
readelf -p .comment host | grep -q 'mold '
./host
