#![forbid(unsafe_code)]
#![cfg(target_os = "linux")]

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

struct Build(PathBuf);

impl Drop for Build {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(dir: &Path, tool: &str, args: &[&str]) -> Vec<u8> {
    let output = Command::new(tool)
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{tool} {args:?} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[test]
fn unchanged_consumer_links_against_checked_wrappers() {
    let dir = Build(env::temp_dir().join(format!("remelt-bound-{}", std::process::id())));
    fs::create_dir(&dir.0).unwrap();
    let root = dir.0.as_path();
    for file in [
        "host_types.h",
        "definitions.c",
        "profile.json",
        "bound_consumer.c",
    ] {
        fs::copy(Path::new("tests/bindings").join(file), root.join(file)).unwrap();
    }
    let clang = env::var("CLANG").unwrap_or_else(|_| "clang".to_owned());
    let flags = [
        "-std=c11",
        "-Wall",
        "-Wextra",
        "-Werror",
        "-fuse-ld=mold",
        "-O2",
    ];
    run(
        root,
        &clang,
        &[
            "-std=c11",
            "-O2",
            "-c",
            "bound_consumer.c",
            "-o",
            "client.o",
        ],
    );
    let mut native = flags.to_vec();
    native.extend(["client.o", "definitions.c", "-o", "native"]);
    run(root, &clang, &native);
    let expected = run(root, "./native", &[]);
    for level in ["-O0", "-O2"] {
        run(
            root,
            &clang,
            &[level, "-S", "-emit-llvm", "definitions.c", "-o", "input.ll"],
        );
        run(
            root,
            env!("CARGO_BIN_EXE_remelt"),
            &["emit", "input.ll", "--emit", "c-abi", "-o", "package"],
        );
        let reject = |header: &str, profile: &str| {
            fs::write(root.join("bad.json"), profile).unwrap();
            let rejected = Command::new("python3")
                .current_dir(root)
                .args(["package/bindings.py", header, "bad.json", "--clang", &clang])
                .output()
                .unwrap();
            assert!(!rejected.status.success(), "accepted {header} {profile}");
        };
        for profile in [
            r#"{"last":{"bytes":{"0":32},"elements":{"0":8}}}"#,
            r#"{"last":{"elements":{"0":4194305}}}"#,
            r#"{"last":{"elements":{"0":{"arg":0}}}}"#,
            r#"{"last":{"elements":{"0":true}}}"#,
            r#"{"probe":{}}"#,
            r#"{"probe":{"bytes":{"1":{"arg":1}}}}"#,
            r#"{"probe":{"bytes":{"1":-1}}}"#,
            r#"{"move_bytes":{"bytes":{"0":8,"1":8},"result":1}}"#,
            r#"{"find":{"bytes":{"0":64}}}"#,
            r#"{"square":{"fuel":true}}"#,
            r#"{"square":{}, "square":{}}"#,
            r#"{"missing":{}}"#,
        ] {
            reject("host_types.h", profile);
        }
        for decl in [
            "double square(double);",
            "float square(float, ...);",
            "float square(float (*f)(float));",
            "float square();",
        ] {
            fs::write(root.join("bad.h"), decl).unwrap();
            reject("bad.h", r#"{"square":{}}"#);
        }
        fs::write(root.join("bad.h"), "int last(const void *, unsigned long);").unwrap();
        reject("bad.h", r#"{"last":{"elements":{"0":{"arg":1}}}}"#);
        for fields in [
            "int x; double y;",
            "int x; void *y;",
            "unsigned x:3; int y;",
        ] {
            fs::write(
                root.join("bad.h"),
                format!(
                    "typedef struct {{ {fields} }} T; T *translate(T *, unsigned long, const T *);"
                ),
            )
            .unwrap();
            reject(
                "bad.h",
                r#"{"translate":{"elements":{"0":{"arg":1},"2":1},"result":0,"padding":"zero"}}"#,
            );
            reject(
                "bad.h",
                r#"{"translate":{"elements":{"0":{"arg":1},"2":1},"result":0}}"#,
            );
        }
        let generated = root.join("package/remelt_bindings.h");
        assert!(!generated.exists());
        run(
            root,
            "python3",
            &[
                "package/bindings.py",
                "host_types.h",
                "profile.json",
                "--clang",
                &clang,
            ],
        );
        let header = fs::read(&generated).unwrap();
        reject("host_types.h", r#"{"square":{}}"#);
        assert_eq!(fs::read(generated).unwrap(), header);
        let shared = level == "-O2";
        if shared {
            run(root, "python3", &["package/build.py", "--shared"]);
        } else {
            run(root, "python3", &["package/build.py"]);
        }
        let object = [
            "package/bindings.py",
            "host_types.h",
            "profile.json",
            "--object",
            "--clang",
            &clang,
        ];
        run(root, "python3", &object);
        let original = fs::read(root.join("package/remelt_bindings.o")).unwrap();
        assert!(
            !Command::new("python3")
                .current_dir(root)
                .args(object)
                .output()
                .unwrap()
                .status
                .success()
        );
        assert_eq!(
            fs::read(root.join("package/remelt_bindings.o")).unwrap(),
            original
        );
        let mut consumer = flags.to_vec();
        consumer.extend([
            "-I.",
            "-include",
            "package/remelt_bindings.h",
            "bound_consumer.c",
        ]);
        let libraries = if shared {
            fs::remove_file(root.join("package/libremelt.a")).unwrap();
            vec!["-Lpackage", "-lremelt", "-Wl,-rpath,$ORIGIN/package"]
        } else {
            vec!["package/libremelt.a"]
        };
        consumer.extend_from_slice(&libraries);
        consumer.extend(["-pthread", "-ldl", "-lm", "-o", "bound"]);
        run(root, &clang, &consumer);
        assert_eq!(run(root, "./bound", &[]), expected);
        let mut relink = flags.to_vec();
        relink.extend(["client.o", "package/remelt_bindings.o"]);
        relink.extend_from_slice(&libraries);
        relink.extend(["-pthread", "-ldl", "-lm", "-o", "relinked"]);
        run(root, &clang, &relink);
        assert_eq!(run(root, "./relinked", &[]), expected);
        for program in ["./bound", "./relinked"] {
            for case in ["overflow", "origin"] {
                let status = Command::new(program)
                    .arg(case)
                    .current_dir(root)
                    .status()
                    .unwrap();
                assert_eq!(status.code(), Some(77), "{program} must reject {case}");
            }
        }
        fs::remove_dir_all(root.join("package")).unwrap();
    }
}
