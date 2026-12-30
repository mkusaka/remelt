#![forbid(unsafe_code)]
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use remelt::{codegen, interpreter, opt, parser};
use std::{env, fmt::Write, fs, path::PathBuf, process::Command};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn scalar_payloads_match_the_native_itanium_runtime() {
    let path = env::temp_dir().join(format!("remelt-payloads-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let dir = Temp(path);
    let run = |name: &str, args: &[&str]| {
        let out = Command::new(name)
            .args(args)
            .current_dir(&dir.0)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    let types = [
        ("bool", "b"),
        ("char", "c"),
        ("signed char", "a"),
        ("unsigned char", "h"),
        ("short", "s"),
        ("unsigned short", "t"),
        ("int", "i"),
        ("unsigned", "j"),
        ("long", "l"),
        ("unsigned long", "m"),
        ("long long", "x"),
        ("unsigned long long", "y"),
        ("float", "f"),
        ("double", "d"),
    ];
    let mut driver = String::from("#include <stdio.h>\n");
    let mut native = String::from("int main(){\n");
    let mut modules = String::new();
    let mut generated = String::from("fn main(){\n");
    let mut expected = String::new();
    let mut units = Vec::new();
    for (i, (ty, id)) in types.into_iter().enumerate() {
        // Keep one descriptor per translated module. The native linker
        // may safely combine them because each has distinct entry points.
        let cc = format!(
            r#"
using T={ty};
extern "C" __attribute__((noinline)) int leaf_{id}(int x) {{
    if (x < 0) throw static_cast<T>(-x);
    return x + 8;
}}
extern "C" int entry_{id}(int x) {{
    try {{
        if (x > 32) throw static_cast<T>(x);
        return leaf_{id}(x);
    }} catch (T value) {{
        return static_cast<int>(value) + 2;
    }}
}}
"#
        );
        fs::write(dir.0.join("input.cc"), cc).unwrap();
        let filename = format!("payload{i}.ll");
        run(
            "clang++",
            &["-O2", "-S", "-emit-llvm", "input.cc", "-o", &filename],
        );
        let ir = fs::read_to_string(dir.0.join(&filename)).unwrap();
        units.push(filename);
        assert!(ir.contains(&format!("@_ZTI{id} = external constant ptr")));
        let mut module = parser::parse(&ir).unwrap_or_else(|e| panic!("{ty}: {e}"));
        let symbol = format!("entry_{id}");
        writeln!(driver, "extern \"C\" int {symbol}(int);").unwrap();
        for pass in 0..2 {
            if pass == 1 {
                opt::promote(&mut module);
                opt::narrow_unsigned(&mut module);
                opt::fold(&mut module);
            }
            for x in -64i32..64 {
                let v = interpreter::run(&module, &symbol, &[x as u64], 500).unwrap() as i32;
                writeln!(expected, "{v}").unwrap();
            }
            writeln!(
                native,
                r#"for(int x=-64;x<64;++x)printf("%d\n",{symbol}(x));"#
            )
            .unwrap();
            let name = format!("case_{i}_{pass}");
            fs::write(
                dir.0.join(format!("{name}.rs")),
                codegen::generate(&module).unwrap(),
            )
            .unwrap();
            writeln!(modules, "mod {name};").unwrap();
            writeln!(generated,r#"for x in -64i32..64 {{println!("{{}}",{name}::run("{symbol}",&[x as u64],500).unwrap() as i32);}}"#).unwrap();
        }
    }
    fs::write(dir.0.join("driver.cc"), driver + &native + "}").unwrap();
    let mut inputs: Vec<&str> = units.iter().map(String::as_str).collect();
    inputs.extend(["driver.cc", "-fuse-ld=mold", "-o", "native"]);
    run("clang++", &inputs);
    let reference = run("./native", &[]);
    assert_eq!(expected.as_bytes(), reference);
    fs::write(dir.0.join("main.rs"), modules + &generated + "}").unwrap();
    run(
        "rustc",
        &[
            "--edition=2024",
            "-Dwarnings",
            "-C",
            "link-arg=-fuse-ld=mold",
            "main.rs",
            "-o",
            "translated",
        ],
    );
    assert_eq!(run("./translated", &[]), reference);
}
