#![forbid(unsafe_code)]

//! A guest can mutate its staging allocation. The caller sees a complete
//! successful result, or retains the entire original slice.
use remelt::{codegen, interpreter, parser};
use std::{env, fmt::Write, fs, path::PathBuf, process::Command};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn copy_back_is_transactional_in_both_engines() {
    let dir = env::temp_dir().join(format!("remelt-buffer-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let scratch = Scratch(dir);
    let dir = &scratch.0;
    fs::write(
        dir.join("bytes.c"),
        r#"
        unsigned change(unsigned char *p, unsigned len, unsigned key) {
            unsigned total = 0;
            for(unsigned i=0; i<len; ++i) {
                p[i] ^= key;
                total += p[i];
            }
            return total;
        }
    "#,
    )
    .unwrap();
    let compiler = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    let output = Command::new(compiler)
        .current_dir(dir)
        .args([
            "-O1",
            "-fno-vectorize",
            "-fno-slp-vectorize",
            "-S",
            "-emit-llvm",
            "bytes.c",
            "-o",
            "-",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut ir = String::from_utf8(output.stdout).unwrap();
    ir.push_str(
        r#"
define i32 @partial(ptr %p) {
  store i8 0, ptr %p
  %q = getelementptr i8, ptr %p, i64 3
  store i8 42, ptr %q
  ret i32 0
}
define i32 @write(ptr %p) {
  store i8 7, ptr %p
  ret i32 55
}
define i32 @uninit(ptr %p, i64 %index) {
  %slot = alloca i8
  store i8 0, ptr %p
  %q = getelementptr i8, ptr %p, i64 %index
  call void @llvm.memcpy.p0.p0.i64(ptr %q, ptr %slot, i64 1, i1 false)
  ret i32 0
}
declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)
"#,
    );
    for n in [15, 16, 128] {
        let parameters = (1..=n).map(|i| format!(", i64 %x{i}")).collect::<String>();
        writeln!(
            ir,
            "define i64 @wide{n}(ptr %p{parameters}) {{\n store i8 9, ptr %p\n ret i64 %x{n}\n}}"
        )
        .unwrap();
    }
    let module = parser::parse(&ir).unwrap();
    let mut rust = codegen::generate(&module).unwrap();
    rust.push_str("\nfn main(){\n");
    let mut exercise = |name: &str,
                        input: &[u8],
                        args: &[u64],
                        fuel: u64,
                        result: Result<u64, &str>,
                        expected: &[u8]| {
        let mut buf = input.to_vec();
        let output = interpreter::run_with_buffer(&module, name, &mut buf, args, fuel);
        assert_eq!(output, result.map_err(String::from), "{name}");
        assert_eq!(buf, expected, "{name}");
        writeln!(
            rust,
            r#"
            let mut buf:Vec<u8>=vec!{input:?};
            assert_eq!(run_with_buffer({name:?},&mut buf,&{args:?},{fuel}),
                       Result::<u64,&str>::{result:?}.map_err(String::from));
            let expected:&[u8]=&{expected:?}; assert_eq!(buf.as_slice(),expected);
        "#
        )
        .unwrap();
    };
    for n in [15, 16, 128] {
        let args = (1..=n).collect::<Vec<u64>>();
        exercise(&format!("wide{n}"), &[0], &args, 100, Ok(n), &[9]);
    }
    for n in [0, 1, 3, 255] {
        let input = (0..n).map(|x| x as u8).collect::<Vec<_>>();
        let expected = input.iter().map(|x| x ^ 0xa5).collect::<Vec<_>>();
        let sum = expected.iter().map(|&x| u64::from(x)).sum();
        exercise("change", &input, &[n, 0xa5], 10000, Ok(sum), &expected);
    }
    let input = [1, 2, 3];
    exercise("partial", &input, &[], 100, Err("out of bounds"), &input);
    exercise(
        "uninit",
        &input,
        &[1],
        100,
        Err("uninitialized output"),
        &input,
    );
    let staged = [0xfe; 257];
    for position in [0, 15, 16, 127, 255, 256] {
        exercise(
            "uninit",
            &staged,
            &[position],
            1000,
            Err("uninitialized output"),
            &staged,
        );
    }
    // Three bytes in, two instructions and three bytes out cost exactly eight units.
    exercise("write", &input, &[], 7, Err("out of fuel"), &input);
    exercise("write", &input, &[], 8, Ok(55), &[7, 2, 3]);
    exercise(
        "change",
        &input,
        &[4, 0x55],
        10000,
        Err("out of bounds"),
        &input,
    );
    exercise("change", &input, &[], 100, Err("argument count"), &input);
    rust.push_str("}\n");
    fs::write(dir.join("run.rs"), rust).unwrap();
    let exe = dir.join(format!("check{}", env::consts::EXE_SUFFIX));
    let mut rc = Command::new("rustc");
    if cfg!(target_os = "linux") {
        rc.args(["-C", "link-arg=-fuse-ld=mold"]);
    }
    assert!(
        rc.current_dir(dir)
            .args(["--edition=2024", "-Dwarnings", "run.rs", "-o"])
            .arg(&exe)
            .status()
            .unwrap()
            .success()
    );
    assert!(Command::new(exe).status().unwrap().success());
}
