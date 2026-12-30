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
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        builder
    };
    #[cfg(not(unix))]
    let builder = fs::DirBuilder::new();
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
    buffer: Option<(usize, &[u8], &[u8])>,
) -> Result<(), String> {
    let mut program = codegen::generate(module)?;
    let dir = workspace()?;
    // Keep binary data and user paths out of generated source. The probe
    // runs with its private directory as cwd and receives no environment.
    if let Some((index, original, output)) = buffer {
        let mut actual = original.to_vec();
        if interpreter::run_with_buffer_at(module, name, &mut actual, args, fuel, index)?
            != expected
            || actual != output
        {
            return Err("optimizer and baseline results differ".into());
        }
        super::write_new(&dir.0.join("input.bin"), original)?;
        super::write_new(&dir.0.join("output.bin"), output)?;
        writeln!(
            program,
            r#"fn main() {{
            let mut data = std::fs::read("input.bin").unwrap();
            if run_with_buffer_at::<{index}>({name:?}, &mut data, &{args:?}, {fuel}) != Ok({expected})
                || data != std::fs::read("output.bin").unwrap() {{ std::process::exit(1); }}
        }}"#
        )
        .unwrap();
    } else {
        if interpreter::run(module, name, args, fuel)? != expected {
            return Err("optimizer and baseline results differ".into());
        }
        writeln!(program, "fn main() {{ if run({name:?}, &{args:?}, {fuel}) != Ok({expected}) {{ std::process::exit(1) }} }}").unwrap();
    }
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
