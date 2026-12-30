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
    fn run(&self, cmd: &mut Command) {
        let output = cmd.current_dir(&self.0).output().unwrap();
        assert!(
            output.status.success(),
            "{cmd:?} exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

// Stage all three vectors before overwriting the first. The unobserved
// shuffle lane becomes concrete via insertelement, as in vectorized copies.
fn kernel(op: &str, width: usize, name: &str) -> String {
    let v = format!("<4 x i{width}>");
    let step = 4 * width / 8;
    let (decl, expr) = if matches!(op, "fshl" | "fshr") {
        (
            format!("declare {v} @llvm.{op}.v4i{width}({v}, {v}, {v})"),
            format!("call {v} @llvm.{op}.v4i{width}({v} %x, {v} %b, {v} %k)"),
        )
    } else if matches!(op, "abs" | "ctlz" | "cttz") {
        (
            format!("declare {v} @llvm.{op}.v4i{width}({v}, i1 immarg)"),
            format!("call {v} @llvm.{op}.v4i{width}({v} %x, i1 false)"),
        )
    } else if matches!(op, "ctpop" | "bswap" | "bitreverse") {
        (
            format!("declare {v} @llvm.{op}.v4i{width}({v})"),
            format!("call {v} @llvm.{op}.v4i{width}({v} %x)"),
        )
    } else if matches!(op, "sadd.sat" | "ssub.sat") {
        (
            format!("declare {v} @llvm.{op}.v4i{width}({v}, {v})"),
            format!("call {v} @llvm.{op}.v4i{width}({v} %x, {v} %k)"),
        )
    } else {
        (String::new(), format!("{op} {v} %x, %k"))
    };
    format!(
        r#"
{decl}
define void @{name}(ptr %base) {{
  %rhs = getelementptr i8, ptr %base, i64 {step}
  %counts = getelementptr i8, ptr %rhs, i64 {step}
  %a = load {v}, ptr %base, align 1
  %b = load {v}, ptr %rhs, align 1
  %k = load {v}, ptr %counts, align 1
  %mix = shufflevector {v} %a, {v} poison, <4 x i32> <i32 3, i32 poison, i32 2, i32 0>
  %lane = extractelement {v} %a, i32 1
  %x = insertelement {v} %mix, i{width} %lane, i32 1
  %out = {expr}
  store {v} %out, ptr %base, align 1
  ret void
}}
"#
    )
}

// Fixed-size records include padding beyond the active vectors. Check the
// entire record, so a correct value stored at the wrong offset cannot pass.
type Record = [u8; 96];

fn sample(width: usize, op: &str, seed: u64) -> (Record, Record) {
    let bytes = width / 8;
    let mut input = [0xa5; 96];
    let mut state = seed.wrapping_add(1);
    for byte in &mut input[..8 * bytes] {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        *byte = (state >> 40) as u8;
    }
    let counts = [seed, !seed, seed.rotate_right(3), state];
    for (slot, count) in input[8 * bytes..12 * bytes]
        .chunks_exact_mut(bytes)
        .zip(counts)
    {
        let count = match op {
            "shl" | "ashr" | "lshr" => count % width as u64,
            "udiv" | "sdiv" | "urem" | "srem" => 1 + count % 127,
            _ => count,
        };
        slot.copy_from_slice(&count.to_le_bytes()[..bytes]);
    }
    let read = |i: usize| {
        let mut lane = [0; 8];
        lane[..bytes].copy_from_slice(&input[i * bytes..(i + 1) * bytes]);
        u64::from_le_bytes(lane)
    };
    let mut expected = input;
    for (i, a) in [3, 1, 2, 0].into_iter().enumerate() {
        let pair = (u128::from(read(a)) << width) | u128::from(read(4 + i));
        let shift = (read(8 + i) % width as u64) as usize;
        let x = read(a);
        let y = read(8 + i);
        let signed = ((x << (64 - width)) as i64) >> (64 - width);
        let result = match op {
            "fshl" => (pair >> (width - shift)) as u64,
            "fshr" => (pair >> shift) as u64,
            "sadd.sat" | "ssub.sat" => {
                let a = i128::from(signed);
                let b = i128::from(((y << (64 - width)) as i64) >> (64 - width));
                let limit = 1i128 << (width - 1);
                let value = if op == "sadd.sat" { a + b } else { a - b };
                value.clamp(-limit, limit - 1) as u64
            }
            "abs" => signed.unsigned_abs(),
            "bitreverse" => (0..width).fold(0, |a, i| (a << 1) | ((x >> i) & 1)),
            "ctpop" => (0..width).map(|i| (x >> i) & 1).sum(),
            "ctlz" => (0..width).rev().take_while(|i| ((x >> i) & 1) == 0).count() as u64,
            "cttz" => (0..width).take_while(|i| ((x >> i) & 1) == 0).count() as u64,
            "bswap" => (0..bytes).fold(0, |a, i| (a << 8) | ((x >> (i * 8)) & 255)),
            "shl" => x << y,
            "lshr" => x >> y,
            "ashr" => (signed >> y) as u64,
            "udiv" => x / y,
            "urem" => x % y,
            "sdiv" => (signed / (y as i64)) as u64,
            "srem" => (signed % (y as i64)) as u64,
            _ => unreachable!(),
        };
        expected[i * bytes..(i + 1) * bytes].copy_from_slice(&result.to_le_bytes()[..bytes]);
    }
    (input, expected)
}

#[test]
fn vector_arithmetic_matches_native_and_independent_lane_results() {
    // Keep rustc's peak memory independent of the number of lane widths.
    for width in [8, 16, 32, 64] {
        compare_width(width);
    }
}

fn compare_width(width: usize) {
    let scratch = Scratch(env::temp_dir().join(format!("remelt-funnel-{}", std::process::id())));
    fs::create_dir(&scratch.0).unwrap();
    let mut ir = String::new();
    let mut driver = String::from("#include <stdio.h>\n");
    let mut names = Vec::new();
    let mut input = Vec::new();
    let mut expected = Vec::new();
    for op in [
        "fshl",
        "fshr",
        "sadd.sat",
        "ssub.sat",
        "shl",
        "ashr",
        "lshr",
        "udiv",
        "sdiv",
        "urem",
        "srem",
        "abs",
        "ctpop",
        "bswap",
        "bitreverse",
        "ctlz",
        "cttz",
    ] {
        if op == "bswap" && width == 8 {
            continue;
        }
        let name = format!("{}{width}", op.replace('.', "_"));
        ir.push_str(&kernel(op, width, &name));
        writeln!(driver, "extern void {name}(unsigned char *);").unwrap();
        names.push(name);
        for seed in 0..256 {
            let (src, dst) = sample(width, op, seed);
            input.push(src);
            expected.push(dst);
        }
    }
    fs::write(scratch.0.join("input.bin"), input.as_flattened()).unwrap();
    fs::write(scratch.0.join("guest.ll"), &ir).unwrap();
    writeln!(
        driver,
        "static void (*const kernels[])(unsigned char *) = {{{}}};",
        names.join(",")
    )
    .unwrap();
    driver.push_str(
        r#"
int main(void) {
    FILE *in = fopen("input.bin","rb"), *out = fopen("native.bin","wb");
    if (!in || !out) return 1;
    unsigned char record[96];
    for (unsigned i=0; i < sizeof kernels / sizeof *kernels; ++i) {
        for (unsigned j=0; j<256; ++j) {
            if (fread(record,1,96,in) != 96) return 2;
            kernels[i](record);
            if (fwrite(record,1,96,out) != 96) return 3;
        }
    }
    return fclose(out) != 0;
}
"#,
    );
    fs::write(scratch.0.join("driver.c"), driver).unwrap();
    let mut clang = Command::new(env::var_os("CLANG").unwrap_or_else(|| "clang".into()));
    if cfg!(target_os = "linux") {
        clang.arg("-fuse-ld=mold");
    }
    let native = scratch.0.join(format!("native{}", env::consts::EXE_SUFFIX));
    scratch.run(
        clang
            .args(["-O2", "driver.c", "guest.ll", "-o"])
            .arg(&native),
    );
    scratch.run(&mut Command::new(native));
    let actual = fs::read(scratch.0.join("native.bin")).unwrap();
    let (records, trailing) = actual.as_chunks::<96>();
    assert!(trailing.is_empty());
    assert_eq!(records.len(), expected.len());
    for (i, (got, want)) in records.iter().zip(&expected).enumerate() {
        assert_eq!(got, want, "native record {i}");
    }

    let mut module = parser::parse(&ir).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::fold(&mut module);
            opt::promote(&mut module);
            opt::narrow_unsigned(&mut module);
        }
        for (i, mut buf) in input.iter().copied().enumerate() {
            let result =
                interpreter::run_with_buffer(&module, &names[i / 256], &mut buf, &[], 1000);
            assert_eq!(result, Ok(0), "record {i}");
            assert_eq!(buf, records[i], "record {i}");
        }
        let mut code = codegen::generate(&module).unwrap();
        writeln!(code, "fn main() {{ let names = {names:?};").unwrap();
        code.push_str(
            r#"
    let mut bytes = std::fs::read("input.bin").unwrap();
    let native = std::fs::read("native.bin").unwrap();
    for (i,buf) in bytes.chunks_exact_mut(96).enumerate() {
        assert_eq!(run_with_buffer(names[i/256],buf,&[],1000),Ok(0));
        assert_eq!(buf,&native[i*96..(i+1)*96],"record {i}");
    }
}
"#,
        );
        fs::write(scratch.0.join("guest.rs"), code).unwrap();
        let generated = scratch
            .0
            .join(format!("generated{}", env::consts::EXE_SUFFIX));
        let mut rustc = Command::new("rustc");
        if cfg!(target_os = "linux") {
            rustc.args(["-C", "link-arg=-fuse-ld=mold"]);
        }
        scratch.run(
            rustc
                .args(["--edition=2024", "-Dwarnings", "guest.rs", "-o"])
                .arg(&generated),
        );
        scratch.run(&mut Command::new(generated));
    }
}
