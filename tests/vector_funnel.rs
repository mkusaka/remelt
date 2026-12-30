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
    } else if matches!(op, "sadd.sat" | "ssub.sat" | "sshl.sat" | "ushl.sat") {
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
            "shl" | "ashr" | "lshr" | "sshl.sat" | "ushl.sat" => count % width as u64,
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
            "sshl.sat" => {
                let limit = 1i128 << (width - 1);
                (i128::from(signed) << y).clamp(-limit, limit - 1) as u64
            }
            "ushl.sat" => (u128::from(x) << y).min((1u128 << width) - 1) as u64,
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
    let operations = [
        "fshl",
        "fshr",
        "sadd.sat",
        "ssub.sat",
        "sshl.sat",
        "ushl.sat",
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
    ];
    let batch_size = if env::var_os("REMELT_LOW_MEMORY").is_some() {
        5
    } else {
        operations.len()
    };
    // Keep rustc's peak memory independent of the number of lane widths.
    for width in [8, 16, 32, 64] {
        for batch in operations.chunks(batch_size) {
            compare_width(width, batch);
        }
    }
}

fn compare_width(width: usize, operations: &[&str]) {
    let scratch = Scratch(env::temp_dir().join(format!("remelt-funnel-{}", std::process::id())));
    fs::create_dir(&scratch.0).unwrap();
    let mut ir = String::new();
    let mut driver = String::from("#include <stdio.h>\n");
    let mut names = Vec::new();
    let mut input = Vec::new();
    let mut expected = Vec::new();
    for &op in operations {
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

#[test]
fn clang_three_way_comparisons_match_both_orders() {
    use interpreter::RegionArg::Offset;
    let scratch = Scratch(env::temp_dir().join(format!("remelt-compare-{}", std::process::id())));
    fs::create_dir(&scratch.0).unwrap();
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    fs::write(
        scratch.0.join("cmp.c"),
        r#"
void signed_cmp(int *restrict out, const int *x,const int *y) {
    for(int i=0;i<16;++i) out[i]=(x[i]>y[i])-(x[i]<y[i]);
}
void unsigned_cmp(int *restrict out, const unsigned *x,const unsigned *y) {
    for(int i=0;i<16;++i) out[i]=(x[i]>y[i])-(x[i]<y[i]);
}
"#,
    )
    .unwrap();
    fs::write(
        scratch.0.join("native.c"),
        r#"
#include <stdio.h>
void signed_cmp(int*, const int*, const int*);
void unsigned_cmp(int*, const unsigned*, const unsigned*);
int main(void) {
    unsigned buf[48];
    FILE *in=fopen("input","rb"),*out=fopen("expected","wb");
    if(!in || !out) return 1;
    for(int i=0;i<256;++i) {
        if(fread(buf,sizeof(buf),1,in)!=1) return 2;
        if(i%2) unsigned_cmp((int*)buf,buf+16,buf+32);
        else signed_cmp((int*)buf,(int*)buf+16,(int*)buf+32);
        if(fwrite(buf,sizeof(buf),1,out)!=1) return 3;
    }
    return fclose(out)!=0;
}
"#,
    )
    .unwrap();
    let mut input = Vec::new();
    let mut x = 19u32;
    for _ in 0..128 {
        let mut row = [0xa5u8; 192];
        for word in row[64..].as_chunks_mut::<4>().0 {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            word.copy_from_slice(&x.to_le_bytes());
        }
        row.copy_within(64..76, 128);
        row[76..80].copy_from_slice(&i32::MIN.to_le_bytes());
        row[140..144].copy_from_slice(&i32::MAX.to_le_bytes());
        input.extend_from_slice(&row);
        input.extend_from_slice(&row);
    }
    fs::write(scratch.0.join("input"), &input).unwrap();
    scratch.run(Command::new(&clang).args(["-O3", "-emit-llvm", "-S", "cmp.c", "-o", "cmp.ll"]));
    scratch.run(Command::new(&clang).args(["-O3", "cmp.c", "native.c", "-o", "oracle.exe"]));
    scratch.run(&mut Command::new(scratch.0.join("oracle.exe")));
    let expected = fs::read(scratch.0.join("expected")).unwrap();
    assert_eq!(input.len(), expected.len());
    let mut m = parser::parse(&fs::read_to_string(scratch.0.join("cmp.ll")).unwrap()).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut m);
            opt::narrow_unsigned(&mut m);
            opt::fold(&mut m);
        }
        for (i, src) in input.as_chunks::<192>().0.iter().enumerate() {
            let mut data = src.to_vec();
            let name = ["signed_cmp", "unsigned_cmp"][i % 2];
            interpreter::run_with_region(
                &m,
                name,
                &mut data,
                &[Offset(0), Offset(64), Offset(128)],
                5000,
            )
            .unwrap();
            assert_eq!(data, &expected[i * 192..(i + 1) * 192]);
        }
        let mut code = codegen::generate(&m).unwrap();
        code.push_str(r#"
fn main(){
    use RegionArg::Offset;
    let mut data=include_bytes!("input").to_vec();
    for (i,row) in data.chunks_exact_mut(192).enumerate(){
        run_with_region(["signed_cmp","unsigned_cmp"][i%2],row,&[Offset(0),Offset(64),Offset(128)],5000).unwrap();
    }
    assert_eq!(data.as_slice(),include_bytes!("expected").as_slice());
}
"#);
        fs::write(scratch.0.join("cmp.rs"), code).unwrap();
        let mut compiler = Command::new("rustc");
        if cfg!(target_os = "linux") {
            compiler.args(["-C", "link-arg=-fuse-ld=mold"]);
        }
        scratch.run(compiler.args([
            "--edition=2024",
            "-Dwarnings",
            "cmp.rs",
            "-o",
            "translated.exe",
        ]));
        scratch.run(&mut Command::new(scratch.0.join("translated.exe")));
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn sse2_quadword_shifts_match_native_for_large_counts() {
    let ir = r#"target triple = "x86_64-pc-linux-gnu"
declare <2 x i64> @llvm.x86.sse2.pslli.q(<2 x i64>, i32)
declare <2 x i64> @llvm.x86.sse2.psrli.q(<2 x i64>, i32)
define void @shift(ptr %out, i32 %n) {
    %l = call <2 x i64> @llvm.x86.sse2.pslli.q(<2 x i64> <i64 -1, i64 1>, i32 %n)
    %r = call <2 x i64> @llvm.x86.sse2.psrli.q(<2 x i64> <i64 -1, i64 -9223372036854775808>, i32 %n)
    %p = getelementptr i8, ptr %out, i64 16
    store <2 x i64> %l, ptr %out, align 1
    store <2 x i64> %r, ptr %p, align 1
    ret void
}"#;
    let w = Scratch(env::temp_dir().join(format!("remelt-sse2-{}", std::process::id())));
    fs::create_dir(&w.0).unwrap();
    fs::write(w.0.join("shift.ll"), ir).unwrap();
    fs::write(
        w.0.join("driver.c"),
        r#"
#include <stdio.h>
void shift(unsigned char *, unsigned);
int main(void) {
    unsigned char output[32];
    for (unsigned n=0; n<=257; ++n) {
        shift(output, n==257 ? ~0u : n);
        if (fwrite(output, 1, 32, stdout) != 32) return 1;
    }
}
"#,
    )
    .unwrap();
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    w.run(Command::new(clang).args(["-O2", "shift.ll", "driver.c", "-o", "native"]));
    let native = Command::new(w.0.join("native")).output().unwrap();
    assert!(native.status.success());
    assert_eq!(native.stdout.len(), 258 * 32);
    fs::write(w.0.join("answers"), &native.stdout).unwrap();
    let mut m = parser::parse(ir).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut m);
            opt::narrow_unsigned(&mut m);
            opt::fold(&mut m);
        }
        for (n, bytes) in (0..=256u64)
            .chain([u32::MAX as u64])
            .zip(native.stdout.as_chunks::<32>().0)
        {
            let mut buf = [0xcc; 32];
            interpreter::run_with_buffer(&m, "shift", &mut buf, &[n], 500).unwrap();
            assert_eq!(&buf, bytes, "count {n}");
            if n >= 64 {
                assert_eq!(buf, [0; 32]);
            }
        }
        let mut code = codegen::generate(&m).unwrap();
        code.push_str(r#"fn main() {
            for (n,bytes) in (0..=256u64).chain([u32::MAX as u64]).zip(include_bytes!("answers").as_chunks::<32>().0) {
                let mut buf=[0xcc;32];
                run_with_buffer("shift",&mut buf,&[n],500).unwrap();
                assert_eq!(&buf,bytes,"count {n}");
            }
        }"#);
        fs::write(w.0.join("check.rs"), code).unwrap();
        w.run(Command::new("rustc").args([
            "--edition=2024",
            "-Funsafe-code",
            "-C",
            "link-arg=-fuse-ld=mold",
            "check.rs",
        ]));
        w.run(&mut Command::new(w.0.join("check")));
    }
    for (from, to) in [
        ("x86_64-", "aarch64-"),
        ("<2 x i64>", "<2 x i32>"),
        ("pslli.q", "psrai.q"),
        ("i32 %n", "i64 %n"),
    ] {
        assert!(parser::parse(&ir.replace(from, to)).is_err(), "{to}");
    }
}

#[test]
fn saturating_shift_observes_only_selected_results() {
    for width in 1..=64 {
        let sign = 1u64 << (width - 1);
        let mask = sign | (sign - 1);
        for op in ["sshl", "ushl"] {
            let ir = format!(
                "define i{width} @entry(i{width} %a, i{width} %b, i1 %use) {{\n %r = call i{width} @llvm.{op}.sat.i{width}(i{width} %a, i{width} %b)\n %out = select i1 %use, i{width} %r, i{width} 1\n ret i{width} %out\n}}"
            );
            let mut m = parser::parse(&ir).unwrap();
            for optimized in [false, true] {
                if optimized {
                    opt::narrow_unsigned(&mut m);
                    opt::fold(&mut m);
                }
                for x in [0, 1, sign - 1, sign, mask] {
                    for k in [0, width - 1, width, mask] {
                        let result = interpreter::run(&m, "entry", &[x, k, 1], 256);
                        if k >= width {
                            assert!(result.is_err());
                            assert_eq!(interpreter::run(&m, "entry", &[x, k, 0], 256), Ok(1));
                        } else {
                            let limit = i128::from(sign);
                            let oracle = if op == "sshl" {
                                let signed = i128::from(x ^ sign) - limit;
                                (signed << k).clamp(-limit, limit - 1) as u64 & mask
                            } else {
                                (u128::from(x) << k).min(mask.into()) as u64
                            };
                            assert_eq!(result, Ok(oracle), "{op} i{width} {x} {k}");
                        }
                    }
                }
            }
        }
    }
}
