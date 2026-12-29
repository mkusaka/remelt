#![forbid(unsafe_code)]
//! Clang supplies both the target layout and an independent C layout oracle.
//! Exercise the actual GEPs from unoptimized C, without reproducing padding
//! rules in Rust or assuming that two fields have different offsets.

use remelt::{Inst, Module, interpreter, parser};
use std::{env, fmt::Write, fs, path::PathBuf, process::Command};

const RECORDS: usize = 96;
const SCALARS: &[&str] = &[
    "unsigned char",
    "short",
    "unsigned",
    "long long",
    "float",
    "double",
    "void *",
];

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn checked(command: &mut Command) -> String {
    let output = command
        .output()
        .expect("Clang and a system linker are required");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

// The first and last array elements expose both the field offset and stride.
// Sizes include odd lengths so later fields can require alignment gaps.
fn field(
    source: &mut String,
    probes: &mut Vec<String>,
    base: &str,
    name: &str,
    ty: usize,
    len: usize,
) {
    let scalar = SCALARS[ty % SCALARS.len()];
    if len == 0 {
        writeln!(source, "  {scalar} {name};").unwrap();
        probes.push(format!("{base}{name}"));
    } else {
        writeln!(source, "  {scalar} {name}[{len}];").unwrap();
        probes.push(format!("{base}{name}[0]"));
        if len > 1 {
            probes.push(format!("{base}{name}[{}]", len - 1));
        }
    }
}

fn fixture() -> String {
    let mut source = String::new();
    let mut oracle =
        String::from("#ifdef ORACLE\n#include <stddef.h>\n#include <stdio.h>\nint main(void) {\n");
    for i in 0..RECORDS {
        let mut fields = Vec::new();
        writeln!(source, "struct Inner{i} {{").unwrap();
        field(&mut source, &mut fields, "item.", "a", i, i % 4);
        field(&mut source, &mut fields, "item.", "b", i / 7, 1 + i % 11);
        field(&mut source, &mut fields, "item.", "c", i * 3 + 1, 0);
        writeln!(source, "}};\nstruct Outer{i} {{").unwrap();
        field(&mut source, &mut fields, "", "before", i + 2, (i / 3) % 5);
        writeln!(source, "  struct Inner{i} item;").unwrap();
        field(
            &mut source,
            &mut fields,
            "",
            "after",
            i * 5 + 4,
            (i + 1) % 6,
        );
        writeln!(source, "}};").unwrap();
        for kind in ["Inner", "Outer"] {
            writeln!(
                source,
                "void size{kind}{i}(void) {{ struct {kind}{i} row; *(unsigned char *)&row = 1; }}"
            )
            .unwrap();
        }
        writeln!(source, "void mark{i}(struct Outer{i} *p) {{").unwrap();
        writeln!(
            oracle,
            "  printf(\"%zu %zu\", sizeof(struct Inner{i}), sizeof(struct Outer{i}));"
        )
        .unwrap();
        for (index, member) in fields.iter().enumerate() {
            writeln!(source, "  *(unsigned char *)&p->{member} = {};", index + 1).unwrap();
            writeln!(
                oracle,
                "  printf(\" %zu\", offsetof(struct Outer{i}, {member}));"
            )
            .unwrap();
        }
        source.push_str("}\n");
        oracle.push_str("  putchar('\\n');\n");
    }
    source.push_str(&oracle);
    source.push_str("  return 0;\n}\n#endif\n");
    source
}

fn allocation(module: &Module, name: &str) -> usize {
    let function = module.functions.iter().find(|f| f.name == name).unwrap();
    let mut sizes = function.blocks.iter().flatten().filter_map(|i| match i {
        Inst::Alloca(_, size) => Some(*size),
        _ => None,
    });
    let size = sizes
        .next()
        .expect("Clang should retain the record alloca at -O0");
    assert!(
        sizes.next().is_none(),
        "{name} must have exactly one alloca"
    );
    size
}

#[test]
fn nested_c_sizes_and_offsets_match_clang() {
    let path = env::temp_dir().join(format!("remelt-layouts-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let scratch = Scratch(path);
    let dir = &scratch.0;
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    let native = dir.join(format!("oracle{}", env::consts::EXE_SUFFIX));
    fs::write(dir.join("records.c"), fixture()).unwrap();
    let mut cc = Command::new(&clang);
    if cfg!(target_os = "linux") {
        cc.arg("-fuse-ld=mold");
    }
    checked(
        cc.current_dir(dir)
            .args(["-std=c11", "-O0", "-DORACLE", "records.c", "-o"])
            .arg(&native),
    );
    let text = checked(&mut Command::new(native));
    let ir = checked(Command::new(clang).current_dir(dir).args([
        "-std=c11",
        "-O0",
        "-S",
        "-emit-llvm",
        "records.c",
        "-o",
        "-",
    ]));
    let module = parser::parse(&ir).unwrap();
    assert_eq!(text.lines().count(), RECORDS);
    let mut checked_offsets = 0;
    for (i, line) in text.lines().enumerate() {
        let mut values = line.split_whitespace().map(|x| x.parse::<usize>().unwrap());
        let inner = values.next().unwrap();
        let outer = values.next().unwrap();
        assert_eq!(
            allocation(&module, &format!("sizeInner{i}")),
            inner,
            "Inner{i}"
        );
        assert_eq!(
            allocation(&module, &format!("sizeOuter{i}")),
            outer,
            "Outer{i}"
        );
        let mut expected = vec![0u8; outer];
        for (k, offset) in values.enumerate() {
            assert_eq!(expected[offset], 0, "duplicate oracle marker for Outer{i}");
            expected[offset] = (k + 1) as u8;
            checked_offsets += 1;
        }
        let mut bytes = vec![0u8; outer];
        interpreter::run_with_buffer(&module, &format!("mark{i}"), &mut bytes, &[], 10000).unwrap();
        assert_eq!(
            bytes, expected,
            "Outer{i} field addresses or untouched padding differ"
        );
    }
    assert!(checked_offsets >= 600);
}
