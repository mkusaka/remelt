#![forbid(unsafe_code)]
#![cfg(target_endian = "little")]

use remelt::{codegen, interpreter, opt, parser};
use std::{env, fmt::Write, fs, path::PathBuf, process::Command};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Scratch {
    fn invoke(&self, cmd: &mut Command) {
        let out = cmd.current_dir(&self.0).output().unwrap();
        assert!(
            out.status.success(),
            "{cmd:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

const OUTPUTS: [&str; 3] = ["low", "high", "mix"];

// Keep the wide product explicit, even for the low half that Clang would
// normally narrow to a 64-bit multiply before emitting optimized IR.
fn kernels() -> String {
    let mut ir = String::new();
    for name in OUTPUTS {
        for vector in [false, true] {
            let (ty, wide, shift) = if vector {
                writeln!(
                    ir,
                    "define void @v{name}(ptr %p) {{
  %q = getelementptr i8, ptr %p, i64 32
  %a = load <4 x i64>, ptr %p, align 1
  %b = load <4 x i64>, ptr %q, align 1"
                )
                .unwrap();
                (
                    "<4 x i64>",
                    "<4 x i128>",
                    "<i128 64, i128 64, i128 64, i128 64>",
                )
            } else {
                writeln!(ir, "define i64 @{name}(i64 %a, i64 %b) {{").unwrap();
                ("i64", "i128", "64")
            };
            writeln!(
                ir,
                "  %x = zext {ty} %a to {wide}
  %y = zext {ty} %b to {wide}
  %product = mul nuw {wide} %x, %y"
            )
            .unwrap();
            if name != "low" {
                writeln!(ir, "  %high = lshr {wide} %product, {shift}").unwrap();
            }
            if name == "mix" {
                writeln!(ir, "  %mix = xor {wide} %high, %product").unwrap();
            }
            let result = if name == "low" { "product" } else { name };
            writeln!(ir, "  %out = trunc {wide} %{result} to {ty}").unwrap();
            if vector {
                writeln!(ir, "  store {ty} %out, ptr %p, align 1\n  ret void\n}}").unwrap();
            } else {
                ir.push_str("  ret i64 %out\n}\n");
            }
        }
    }
    ir
}

fn samples() -> Vec<[u64; 8]> {
    let edges = [
        0,
        1,
        2,
        (1 << 32) - 1,
        1 << 32,
        (1 << 32) + 1,
        (1 << 63) - 1,
        1 << 63,
        u64::MAX - 1,
        u64::MAX,
        0xaaaa_aaaa_aaaa_aaaa,
        0x5555_5555_5555_5555,
    ];
    let mut rows = Vec::new();
    for i in 0..edges.len() {
        for j in (0..edges.len()).step_by(4) {
            let mut row = [0; 8];
            for lane in 0..4 {
                row[lane] = edges[(i + lane) % edges.len()];
                row[lane + 4] = edges[j + lane];
            }
            rows.push(row);
        }
    }
    let mut state = 7u64;
    rows.extend((0..128).map(|_| {
        std::array::from_fn(|_| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            state
        })
    }));
    rows
}

const DRIVER: &str = r#"
#include <stdint.h>
#include <stdio.h>
#include <string.h>
typedef uint64_t word;
extern word low(word,word), high(word,word), mix(word,word);
extern void vlow(word *), vhigh(word *), vmix(word *);
int main(void) {
    word (*scalar[])(word,word) = {low, high, mix};
    void (*vector[])(word *) = {vlow, vhigh, vmix};
    FILE *in = fopen("input.bin","rb"), *out = fopen("native.bin","wb");
    word input[8], row[8];
    if (!in || !out) return 1;
    while (fread(input,sizeof input,1,in) == 1) {
        for (int i=0; i<3; ++i) {
            memcpy(row,input,sizeof row);
            vector[i](row);
            for (int k=0; k<4; ++k)
                if (row[k] != scalar[i](input[k],input[k+4])) return 2;
            if (fwrite(row,sizeof row,1,out) != 1) return 3;
        }
    }
    return ferror(in) || fclose(out);
}
"#;

const CHECK: &str = r#"
fn main() {
    let input=std::fs::read("input.bin").unwrap();
    let native=std::fs::read("native.bin").unwrap();
    let mut results=native.chunks_exact(64);
    for (i,row) in input.chunks_exact(64).enumerate() {
        let word=|b:&[u8], k:usize|u64::from_le_bytes(b[k*8..][..8].try_into().unwrap());
        for name in ["low","high","mix"] {
            let expected=results.next().unwrap();
            let mut bytes=row.to_vec();
            assert_eq!(run_with_buffer(&format!("v{name}"), &mut bytes,&[],1000),Ok(0));
            assert_eq!(bytes,expected,"v{name} row {i}");
            for k in 0..4 {
                let args=[word(row,k),word(row,k+4)];
                assert_eq!(run(name,&args,1000),Ok(word(expected,k)),"{name} row {i} lane {k}");
            }
        }
    }
    assert!(results.next().is_none());
}
"#;

#[test]
fn unsigned_widening_products_match_native_scalar_and_vector_lanes() {
    let root = env::temp_dir().join(format!("remelt-wide-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let dir = Scratch(root);
    let ir = kernels();
    let rows = samples();
    let input: Vec<_> = rows
        .as_flattened()
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    fs::write(dir.0.join("input.bin"), &input).unwrap();
    fs::write(dir.0.join("guest.ll"), &ir).unwrap();
    fs::write(dir.0.join("driver.c"), DRIVER).unwrap();
    let mut clang = Command::new(env::var_os("CLANG").unwrap_or_else(|| "clang".into()));
    if cfg!(target_os = "linux") {
        clang.arg("-fuse-ld=mold");
    }
    let native = dir.0.join(format!("native{}", env::consts::EXE_SUFFIX));
    dir.invoke(
        clang
            .args(["-O2", "guest.ll", "driver.c", "-o"])
            .arg(&native),
    );
    dir.invoke(&mut Command::new(native));
    let output = fs::read(dir.0.join("native.bin")).unwrap();
    assert_eq!(output.len(), 3 * input.len());
    for (i, row) in rows.iter().enumerate() {
        for lane in 0..4 {
            let product = u128::from(row[lane]) * u128::from(row[lane + 4]);
            let low = product as u64;
            let high = (product >> 64) as u64;
            for (j, expected) in [low, high, low ^ high].into_iter().enumerate() {
                let start = (3 * i + j) * 64 + 8 * lane;
                assert_eq!(output[start..start + 8], expected.to_le_bytes());
                assert_eq!(output[start + 32..start + 40], row[lane + 4].to_le_bytes());
            }
        }
    }
    let mut module = parser::parse(&ir).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut module);
            opt::narrow_unsigned(&mut module);
            opt::fold(&mut module);
        }
        for (i, row) in rows.iter().enumerate() {
            for (j, name) in OUTPUTS.iter().enumerate() {
                let start = (3 * i + j) * 64;
                let expected = &output[start..start + 64];
                let mut bytes = input[64 * i..64 * i + 64].to_vec();
                assert_eq!(
                    interpreter::run_with_buffer(
                        &module,
                        &format!("v{name}"),
                        &mut bytes,
                        &[],
                        1000
                    ),
                    Ok(0)
                );
                assert_eq!(bytes, expected, "v{name} row {i}");
                for lane in 0..4 {
                    let args = [row[lane], row[lane + 4]];
                    let word = u64::from_le_bytes(expected[8 * lane..][..8].try_into().unwrap());
                    assert_eq!(
                        interpreter::run(&module, name, &args, 1000),
                        Ok(word),
                        "{name} row {i} lane {lane}"
                    );
                }
            }
        }
        let mut code = codegen::generate(&module).unwrap();
        code.push_str(CHECK);
        fs::write(dir.0.join("guest.rs"), code).unwrap();
        let generated = dir.0.join(format!("generated{}", env::consts::EXE_SUFFIX));
        let mut rustc = Command::new("rustc");
        if cfg!(target_os = "linux") {
            rustc.args(["-C", "link-arg=-fuse-ld=mold"]);
        }
        dir.invoke(
            rustc
                .args([
                    "--edition=2024",
                    "-Dwarnings",
                    "-Funsafe-code",
                    "guest.rs",
                    "-o",
                ])
                .arg(&generated),
        );
        dir.invoke(&mut Command::new(generated));
    }
}

#[test]
fn reject_unsupported_wide_operands_before_truncation() {
    let ir = kernels();
    parser::parse(&ir).unwrap();
    for (from, to, reason) in [
        (
            "zext i64 %a to i128",
            "zext i64 %a to <1 x i128>",
            "wide extension shape mismatch",
        ),
        (
            "trunc i128 %product to i64",
            "trunc i128 %product to <1 x i64>",
            "wide truncation shape mismatch",
        ),
        (
            "mul nuw i128",
            "mul nuw <1 x i128>",
            "wide operand type mismatch",
        ),
        (
            "lshr i128 %product, 64",
            "lshr i128 %product, 63",
            "unsupported wide operation",
        ),
        (
            "<i128 64, i128 64,",
            "<i128 64, i128 65,",
            "unsupported wide operation",
        ),
        (
            "xor i128 %high, %product",
            "mul i128 %high, %product",
            "unsupported wide operation",
        ),
        (
            "mul nuw i128 %x, %y",
            "mul nuw i128 %x, 18446744073709551616",
            "expected unsigned word constant",
        ),
    ] {
        let changed = ir.replacen(from, to, 1);
        let error = parser::parse(&changed).unwrap_err();
        assert!(error.contains(reason), "{to}: {error}");
    }
}

#[test]
fn wide_load_store_use_two_little_endian_words_and_check_the_entire_range() {
    use remelt::{interpreter::run_with_buffer, parser::parse};
    let ir = "define i64 @product(ptr %out, i64 %arg) {
  %scratch = alloca i128, align 16
  %extended = zext i64 %arg to i128
  %product = mul nuw i128 %extended, 11400714785074694791
  store i128 %product, ptr %scratch, align 16
  %value = load i128, ptr %scratch, align 16
  store i128 %value, ptr %out, align 1
  %read = load i128, ptr %out, align 1
  %shift = lshr i128 %read, 64
  %result = trunc nuw i128 %shift to i64
  ret i64 %result
}";
    let m = parse(ir).unwrap();
    for x in [0, 1, 2, 1 << 63, u64::MAX] {
        let product = u128::from(x) * 11400714785074694791;
        let mut buf = [0xee; 17];
        assert_eq!(
            run_with_buffer(&m, "product", &mut buf, &[x], 512),
            Ok((product >> 64) as u64)
        );
        assert_eq!(buf[..16], product.to_le_bytes());
        assert_eq!(buf[16], 0xee);
        let mut short = [0xee; 15];
        assert!(run_with_buffer(&m, "product", &mut short, &[x], 512).is_err());
        assert_eq!(short, [0xee; 15]);
    }
    let partial = parse(&ir.replace("store i128 %product", "store i64 %arg")).unwrap();
    assert!(run_with_buffer(&partial, "product", &mut [0; 16], &[42], 512).is_err());
    for bad in [
        "%d = store i128 %product",
        "store i128 %arg",
        "store volatile i128 %product",
    ] {
        assert!(parse(&ir.replace("store i128 %product", bad)).is_err());
    }
}
