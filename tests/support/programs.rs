//! Test-local reuse for self-contained emitted Rust. Do not use this with
//! include files, environment-dependent macros, or changing compiler flags.
use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

pub struct Programs {
    dir: PathBuf,
    optimize: bool,
    built: HashMap<String, PathBuf>,
}

impl Programs {
    // Each caller owns a fresh temporary directory for exactly one test.
    pub fn new(dir: &Path, optimize: bool) -> Self {
        Self {
            dir: dir.to_owned(),
            optimize,
            built: HashMap::new(),
        }
    }

    pub fn run(&mut self, source: String) -> Vec<u8> {
        // Compare the entire program including its driver. Clang levels and
        // folding can converge, but even a one-byte change needs a fresh build.
        let id = self.built.len();
        let exe = self.built.entry(source).or_insert_with_key(|program| {
            let binary = self
                .dir
                .join(format!("generated{id}{}", env::consts::EXE_SUFFIX));
            fs::write(self.dir.join("generated.rs"), program).unwrap();
            let mut cmd = Command::new("rustc");
            cmd.current_dir(&self.dir)
                .args(["--edition=2024", "-Funsafe-code", "-Dwarnings"]);
            if self.optimize {
                cmd.arg("-O");
            }
            if cfg!(target_os = "linux") {
                cmd.args(["-C", "link-arg=-fuse-ld=mold"]);
            }
            let status = cmd
                .args(["generated.rs", "-o"])
                .arg(&binary)
                .status()
                .unwrap();
            assert!(status.success(), "generated program {id} failed to compile");
            binary
        });

        // Always start a new process and compare its output to this case's oracle.
        let result = Command::new(&*exe).current_dir(&self.dir).output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    }
}
