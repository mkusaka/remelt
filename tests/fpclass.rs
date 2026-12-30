#![forbid(unsafe_code)]

use remelt::{codegen, interpreter, opt, parser};
use std::{env, fmt::Write, fs, process::Command};

fn probes() -> String {
    let mut ir = String::new();
    for (w, ty) in [(32, "float"), (64, "double")] {
        writeln!(ir, "declare i1 @llvm.is.fpclass.f{w}({ty}, i32 immarg)").unwrap();
        writeln!(
            ir,
            "define i32 @probe{w}(i{w} %x) {{\n %a = bitcast i{w} %x to {ty}"
        )
        .unwrap();
        let mut prev = "0".to_string();
        for (i, mask) in [1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 3, 516, 96, 1023, 0]
            .into_iter()
            .enumerate()
        {
            writeln!(
                ir,
                " %c{i} = call i1 @llvm.is.fpclass.f{w}({ty} %a, i32 {mask})
 %v{i} = zext i1 %c{i} to i32
 %f{i} = shl i32 %v{i}, {i}
 %r{i} = or i32 %f{i}, {prev}"
            )
            .unwrap();
            prev = format!("%r{i}");
        }
        writeln!(ir, " ret i32 {prev}\n}}").unwrap();
    }
    ir
}

#[test]
fn ten_classes_and_combined_masks_match_native_llvm() {
    let dir = env::temp_dir().join(format!("remelt-fpclass-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let invoke = |cmd: &mut Command| {
        let r = cmd.current_dir(&dir).output().unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        r.stdout
    };
    let ir = probes();
    fs::write(dir.join("probes.ll"), &ir).unwrap();
    // Pass integer bits across the C boundary, especially for signaling NaNs.
    fs::write(
        dir.join("main.c"),
        r#"
#include <inttypes.h>
#include <stdio.h>
uint32_t probe32(uint32_t);
uint32_t probe64(uint64_t);
int main(void) {
    for (int w=32; w<=64; w+=32) {
        uint64_t normal=UINT64_C(1)<<(w==32 ? 23 : 52);
        uint64_t inf=normal*(w==32 ? 255 : 2047);
        uint64_t edge[]={0,1,normal-1,normal,normal+1,inf-1,inf,inf+1,
                         inf+normal/2-1,inf+normal/2,inf+normal/2+1,inf+normal-1};
        for (unsigned i=0;i<sizeof(edge)/sizeof(*edge);i++) {
            for (unsigned sign=0;sign<=1;sign++) {
                uint64_t bits=edge[i]|((uint64_t)sign<<(w-1));
                uint32_t flags=w==32 ? probe32((uint32_t)bits) : probe64(bits);
                printf("probe%d %" PRIu64 " %" PRIu32 "\n", w,bits,flags);
            }
        }
    }
}
"#,
    )
    .unwrap();
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    invoke(Command::new(clang).args(["-O2", "probes.ll", "main.c", "-o", "native"]));
    let output = invoke(&mut Command::new(dir.join("native")));
    let rows = std::str::from_utf8(&output).unwrap();
    assert_eq!(rows.lines().count(), 48);
    let mut module = parser::parse(&ir).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut module);
            opt::narrow_unsigned(&mut module);
            opt::fold(&mut module);
        }
        let mut code = codegen::generate(&module).unwrap();
        code.push_str("fn main() {\n");
        for row in rows.lines() {
            let mut fields = row.split_whitespace();
            let name = fields.next().unwrap();
            let bits = fields.next().unwrap().parse::<u64>().unwrap();
            let expected = fields.next().unwrap().parse::<u64>().unwrap();
            assert_eq!((expected & 1023).count_ones(), 1);
            assert_eq!(
                interpreter::run(&module, name, &[bits], 500),
                Ok(expected),
                "{row}"
            );
            writeln!(
                code,
                "assert_eq!(run({name:?},&[{bits}],500), Ok({expected}));"
            )
            .unwrap();
        }
        code.push_str("}\n");
        fs::write(dir.join("check.rs"), code).unwrap();
        invoke(Command::new("rustc").args([
            "--edition=2024",
            "-Funsafe-code",
            "-C",
            "link-arg=-fuse-ld=mold",
            "check.rs",
        ]));
        invoke(&mut Command::new(dir.join("check")));
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn classification_requires_exact_scalar_signature_and_immediate_mask() {
    let ir = "define i1 @test(double %v, i32 %mask) {
        %x = call i1 @llvm.is.fpclass.f64(double %v, i32 3)
        ret i1 %x
    }";
    for (from, to) in [
        ("call i1", "call i32"),
        ("call i1", "call fastcc i1"),
        ("f64", "f32"),
        ("f64", "f16"),
        ("i32 3", "i64 3"),
        ("i32 3", "i32 1024"),
        ("i32 3", "i32 -1"),
        ("i32 3", "i32 %mask"),
        ("i32 3", "i32 3, i32 4"),
    ] {
        assert!(parser::parse(&ir.replace(from, to)).is_err(), "{to}");
    }
    let constant = ir.replace("double %v, i32 3", "double 0x7FF8000000000001, i32 2");
    let mut m = parser::parse(&constant).unwrap();
    assert_eq!(opt::fold(&mut m), 1);
    assert_eq!(interpreter::run(&m, "test", &[0, 0], 500), Ok(1));
    let poison = ir.replace("double %v, i32 3", "double poison, i32 3");
    let m = parser::parse(&poison).unwrap();
    assert!(interpreter::run(&m, "test", &[0, 0], 500).is_err());
}
