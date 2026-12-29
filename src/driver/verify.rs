//! A concrete differential check for trusted local inputs.
use remelt::{Module, codegen, interpreter};
use std::{
    env,
    fmt::Write,
    fs,
    path::PathBuf,
    process::{Command, Stdio},
};

struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn workspace() -> Result<Work, String> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    let root =
        fs::canonicalize(env::temp_dir()).map_err(|_| "cannot locate temporary directory")?;
    for n in 0..16 {
        let dir = root.join(format!("remelt-verify-{}-{n}", std::process::id()));
        match builder.create(&dir) {
            Ok(()) => return Ok(Work(dir)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            _ => break,
        }
    }
    Err("cannot create verification directory".into())
}

pub fn check(
    module: &Module,
    name: &str,
    args: &[u64],
    fuel: u64,
    expected: u64,
) -> Result<(), String> {
    if interpreter::run(module, name, args, fuel)? != expected {
        return Err("optimizer and baseline results differ".into());
    }
    let mut program = codegen::generate(module)?;
    // The name must already designate a function in the validated module.
    writeln!(program, "fn main() {{ if run({name:?}, &{args:?}, {fuel}) != Ok({expected}) {{ std::process::exit(1) }} }}").unwrap();
    let dir = workspace()?;
    let exe = dir.0.join(format!("probe{}", env::consts::EXE_SUFFIX));
    super::write_new(&dir.0.join("probe.rs"), &program)?;
    let mut cmd = Command::new("rustc");
    if cfg!(target_os = "linux") {
        cmd.args(["-C", "link-arg=-fuse-ld=mold"]);
    }
    let built = super::process::status(
        cmd.current_dir(&dir.0)
            .args(["--edition=2024", "-Funsafe-code", "-O", "probe.rs", "-o"])
            .arg(&exe)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
        180,
    )?;
    if !built.success() {
        return Err("generated program failed to compile (check rustc and linker)".into());
    }
    let result = super::process::status(
        Command::new(exe)
            .env_clear()
            .current_dir(&dir.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
        30,
    )?;
    if result.success() {
        Ok(())
    } else {
        Err("generated program failed or returned a different result".into())
    }
}
