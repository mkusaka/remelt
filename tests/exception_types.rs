#![forbid(unsafe_code)]
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use remelt::{codegen, interpreter, opt, parser};
use std::{env, fmt::Write, fs, path::PathBuf, process::Command};

const TYPES: [(&str, &str); 14] = [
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

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Temp {
    fn run(&self, name: &str, args: &[&str]) -> Vec<u8> {
        let out = Command::new(name)
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{name} failed with {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }
}

#[test]
fn scalar_payloads_match_the_native_itanium_runtime() {
    let path = env::temp_dir().join(format!("remelt-payloads-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let dir = Temp(path);
    let run = |name: &str, args: &[&str]| dir.run(name, args);
    let mut driver = String::from("#include <stdio.h>\n");
    let mut native = String::from("int main(){\n");
    let mut batches = Vec::new();
    let mut modules = String::new();
    let mut generated = String::from("fn main(){\n");
    let mut expected = String::new();
    let mut units = Vec::new();
    for (i, (ty, id)) in TYPES.into_iter().enumerate() {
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
        let mut baseline = String::new();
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
            let code = codegen::generate(&module).unwrap();
            // Compile identical output only once, but exercise both call sites.
            let name = if pass == 1 && code == baseline {
                format!("case_{i}_0")
            } else {
                let name = format!("case_{i}_{pass}");
                fs::write(dir.0.join(format!("{name}.rs")), &code).unwrap();
                writeln!(modules, "mod {name};").unwrap();
                baseline = code;
                name
            };
            writeln!(generated,r#"for x in -64i32..64 {{println!("{{}}",{name}::run("{symbol}",&[x as u64],500).unwrap() as i32);}}"#).unwrap();
        }
        // Bound peak compiler memory while keeping the native order.
        if (i + 1) % 4 == 0 || i + 1 == TYPES.len() {
            batches.push(modules + &generated + "}");
            modules = String::new();
            generated = String::from("fn main(){\n");
        }
    }
    fs::write(dir.0.join("driver.cc"), driver + &native + "}").unwrap();
    let mut inputs: Vec<&str> = units.iter().map(String::as_str).collect();
    inputs.extend(["driver.cc", "-fuse-ld=mold", "-o", "native"]);
    run("clang++", &inputs);
    let reference = run("./native", &[]);
    assert_eq!(expected.as_bytes(), reference);
    let mut actual = Vec::new();
    for batch in batches {
        fs::write(dir.0.join("main.rs"), batch).unwrap();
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
        actual.extend(run("./translated", &[]));
    }
    assert_eq!(actual, reference);
}

#[test]
fn mixed_handlers_skip_misses_and_preserve_dynamic_type() {
    let path = env::temp_dir().join(format!("remelt-mixed-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let dir = Temp(path);
    let run = |name: &str, args: &[&str]| dir.run(name, args);
    let mut source = String::from(
        r#"
extern "C" __attribute__((noinline)) int produce(int x) {
    if (x < 0) throw -x;
    if (x > 8) throw (double)x + 0.5;
    return x+3;
}
extern "C" __attribute__((noinline)) int integers(int x) {
    try { return produce(x)+1; } catch(int n) { return n+2; }
}
extern "C" int chain(int x) {
    try { return integers(x)+2; } catch(double v) { return (int)(v*2); }
}
extern "C" int both(int x) {
    try { return produce(x); } catch(double v) { return (int)(v*4); } catch(int n) { return n+7; }
}
extern "C" int wild(int x) {
    try { return produce(x); } catch(int n) { return n+8; } catch(...) { return 37; }
}
extern "C" __attribute__((noinline)) int rethrow(int x) {
    try { return produce(x); }
    catch (int &n) { n += 9; throw; }
    catch (double &f) { f *= 2.0; throw; }
}
extern "C" int repeat(int x) {
    try { return rethrow(x); }
    catch (double f) { return (int)(f*8); }
    catch (int n) { return n+23; }
}
extern "C" __attribute__((noinline)) int transform(int x) {
    try { return produce(x); }
    catch (int n) { return produce(n); }
}
extern "C" int nested(int x) {
    try { return transform(x); }
    catch (double f) { return (int)(f*8); }
    catch (int n) { return n+23; }
}
extern "C" __attribute__((noinline)) int exchange(int x) {
    try { return produce(x); }
    catch (int n) { throw (double)n + 0.25; }
}
extern "C" int replacement(int x) {
    try { return exchange(x); }
    catch (double f) { return (int)(f*8); }
}
extern "C" int nested_local(int n) {
  try {
    try { return produce(n); }
    catch (int i) { throw (double)i + 0.5; }
  }
  catch (double f) { return (int)(f * 4); }
}
extern "C" int nested_rethrow(int n) {
  try {
    try { return produce(n); }
    catch (int& i) { ++i; throw; }
  }
  catch (int i) { return i + 3; }
  catch (...) { return -1; }
}
extern "C" int nested_default(int n) {
  try {
    try { return produce(n); }
    catch (int& i) { ++i; throw; }
  }
  catch (...) { return 41; }
}
"#,
    );
    // Distinguish equal-width scalar types using the selected handler,
    // even when reading the object would give an identical integer.
    source.push_str(
        r#"extern "C" __attribute__((noinline)) int dispatch(int x) {
"#,
    );
    for (i, (ty, _)) in TYPES.iter().enumerate() {
        writeln!(source, "if (x == {i}) throw static_cast<{ty}>(1);").unwrap();
    }
    source.push_str(
        r#"if (x == 14) throw static_cast<const char*>(nullptr);
return -1;
}
extern "C" int every(int x) {
    try { return dispatch(x); }
    catch (const char* p) { return p == nullptr ? 225 : 226; }
"#,
    );
    for (i, (ty, _)) in TYPES.iter().enumerate().rev() {
        writeln!(source, "catch ({ty} v) {{ return (int)v + {i}*16; }}").unwrap();
    }
    source.push_str("}\n");
    fs::write(dir.0.join("mixed.cc"), source).unwrap();
    let entries = [
        "chain",
        "both",
        "wild",
        "repeat",
        "every",
        "nested",
        "replacement",
        "nested_local",
        "nested_rethrow",
        "nested_default",
    ];
    let mut driver = String::from("#include <stdio.h>\n");
    for name in entries {
        writeln!(driver, r#"extern "C" int {name}(int);"#).unwrap();
    }
    driver.push_str("int main() { for (int x=-128;x<128;x++) {\n");
    for name in entries {
        writeln!(driver, r#"printf("%d\n",{name}(x));"#).unwrap();
    }
    driver.push_str("}}\n");
    fs::write(dir.0.join("driver.cc"), driver).unwrap();
    for level in ["-O0", "-O2"] {
        run(
            "clang++",
            &[level, "-S", "-emit-llvm", "mixed.cc", "-o", "mixed.ll"],
        );
        run(
            "clang++",
            &["mixed.ll", "driver.cc", "-fuse-ld=mold", "-o", "native"],
        );
        let native = run("./native", &[]);
        let ir = fs::read_to_string(dir.0.join("mixed.ll")).unwrap();
        assert!(ir.contains("catch ptr @_ZTIPKc"));
        for (_, id) in TYPES {
            assert!(ir.contains(&format!("catch ptr @_ZTI{id}")));
        }
        let mut module = parser::parse(&ir).unwrap();
        for pass in 0..2 {
            if pass == 1 {
                opt::promote(&mut module);
                opt::narrow_unsigned(&mut module);
                opt::fold(&mut module);
            }
            assert_eq!(
                interpreter::run(&module, "integers", &[11], 500),
                Err("uncaught exception".into())
            );
            let mut expected = String::new();
            for x in -128i32..128 {
                for name in entries {
                    let value = interpreter::run(&module, name, &[x as u64], 500).unwrap() as i32;
                    writeln!(expected, "{value}").unwrap();
                }
            }
            assert_eq!(native, expected.as_bytes());
            let mut code = codegen::generate(&module).unwrap();
            writeln!(code, "const ENTRIES: &[&str] = &{entries:?};").unwrap();
            code.push_str(
                r#"
fn main() {
    let mut m=Instance::new();
    for x in -128i32..128 {
        for name in ENTRIES {
            let value=m.run(name,&[x as u64],500).unwrap() as i32;
            // These functions have no surviving globals or heap allocations.
            // Check every return before reusing the instance for another call.
            let Instance(Session(Some(machine)))=&m else { panic!("closed after {name}") };
            assert_eq!(machine.live,0,"{name}({x})");
            assert!(machine.heap.is_empty() && machine.stack.is_empty());
            assert!(machine.storage.is_empty() && machine.exception.is_none());
            println!("{value}");
        }
    }
    assert_eq!(m.run("integers",&[11],500),Err("uncaught exception".into()));
    assert_eq!(m.run("chain",&[0],500),Err("instance closed".into()));
}
"#,
            );
            fs::write(dir.0.join("mixed.rs"), code).unwrap();
            run(
                "rustc",
                &[
                    "--edition=2024",
                    "-Dwarnings",
                    "-C",
                    "link-arg=-fuse-ld=mold",
                    "mixed.rs",
                    "-o",
                    "translated",
                ],
            );
            assert_eq!(run("./translated", &[]), native);
        }
    }
}

#[test]
fn string_literal_exceptions_keep_the_pointer_and_release_the_box() {
    let path = env::temp_dir().join(format!("remelt-strings-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let dir = Temp(path);
    fs::write(
        dir.0.join("message.cc"),
        r#"
extern "C" __attribute__((noinline)) int leaf_PKc(int x) {
    if (x < -16) throw "negative";
    if (x < 0) throw static_cast<const char*>(nullptr);
    if (x < 8) throw (long long)x;
    if (x < 16) throw (double)x + 0.5;
    if (x < 24) throw x;
    return x + 8;
}
extern "C" __attribute__((noinline)) int relay_PKc(int x) {
    try { return leaf_PKc(x); }
    catch (const char *&msg) {
        if (x < -32) { ++msg; throw; }
        return msg ? (unsigned char)msg[0] : 0;
    }
    catch (long long v) { return (int)v + 70; }
}
extern "C" int entry_PKc(int x) {
    try {
        if (x > 32) throw "high";
        return relay_PKc(x);
    } catch (const char *msg) {
        return (unsigned char)msg[1] + 2;
    }
    catch (double v) { return (int)(v*4); }
    catch (...) { return 91; }
}
"#,
    )
    .unwrap();
    fs::write(
        dir.0.join("driver.cc"),
        r#"
#include <stdio.h>
extern "C" int entry_PKc(int);
int main() {
    for (int x=-64;x<64;x++) printf("%d\n",entry_PKc(x));
}
"#,
    )
    .unwrap();
    for level in ["-O0", "-O2"] {
        dir.run(
            "clang++",
            &[level, "-S", "-emit-llvm", "message.cc", "-o", "message.ll"],
        );
        dir.run(
            "clang++",
            &["message.ll", "driver.cc", "-fuse-ld=mold", "-o", "native"],
        );
        let native = dir.run("./native", &[]);
        let ir = fs::read_to_string(dir.0.join("message.ll")).unwrap();
        let projection = ir
            .lines()
            .find(|s| s.contains(" = getelementptr i8, ptr %") && s.ends_with(" 32"))
            .expect("pointer catch reference");
        let wrong_offset = ir.replace(projection, &projection.replace(" 32", " 24"));
        assert!(parser::parse(&wrong_offset).is_err());
        let wrong_target = ir.replace("x86_64-", "aarch64-");
        assert!(parser::parse(&wrong_target).is_err());
        for id in ["PKc", "x", "d", "i"] {
            assert!(ir.contains(&format!("@_ZTI{id} = external constant ptr")));
        }
        let duplicate = ir.replace("@_ZTIPKc", "@_ZTIx");
        assert!(parser::parse(&duplicate).is_err());
        assert!(parser::parse(&ir.replace("@_ZTIPKc", "@_ZTIPc")).is_err());
        let mut module = parser::parse(&ir).unwrap();
        for pass in 0..2 {
            if pass == 1 {
                opt::promote(&mut module);
                opt::narrow_unsigned(&mut module);
                opt::fold(&mut module);
            }
            let mut expected = String::new();
            for x in -64i32..64 {
                let value = interpreter::run(&module, "entry_PKc", &[x as u64], 500).unwrap();
                writeln!(expected, "{value}").unwrap();
            }
            assert_eq!(native, expected.as_bytes());
            let mut code = codegen::generate(&module).unwrap();
            code.push_str(
                r#"
fn main() {
    let mut m=Instance::new();
    for x in -64i32..64 {
        println!("{}",m.run("entry_PKc",&[x as u64],500).unwrap());
        let Instance(Session(Some(machine)))=&m else { panic!("closed") };
        assert!(machine.heap.is_empty() && machine.exception.is_none());
    }
}
"#,
            );
            fs::write(dir.0.join("message.rs"), code).unwrap();
            dir.run(
                "rustc",
                &[
                    "--edition=2024",
                    "-Dwarnings",
                    "-C",
                    "link-arg=-fuse-ld=mold",
                    "message.rs",
                    "-o",
                    "translated",
                ],
            );
            assert_eq!(dir.run("./translated", &[]), native);
        }
    }
}
