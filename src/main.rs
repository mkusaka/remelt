#![forbid(unsafe_code)]
#[path = "driver/abi.rs"]
mod abi;
#[path = "driver/process.rs"]
mod process;
#[path = "driver/verify.rs"]
mod verify;
use process::decode;
use remelt::{codegen, interpreter, opt, parser};
use std::{
    env,
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    process::{Command, ExitCode, Stdio},
};

const HELP:&str="remelt [check|run|verify|emit] INPUT.ll|INPUT.bc [--link MODULE]... [--emit rust|crate|c-abi] [-o OUTPUT | --check-output FILE] [--opt] [--zero-malloc] [--guest-global NAME]... [--fuel N] [--buffer FILE [--buffer-index N] [--buffer-out NEW_FILE]] [-- FUNCTION [U64 ...]]
Default command: emit. Generated Rust goes to stdout by default. Use -o to create a new file.
Use --check-output FILE to compare generated Rust without writing.
Crate and C ABI output require -o followed by a new directory name.
Bitcode requires llvm-dis in PATH. Linking requires llvm-link. Use trusted inputs.\nVerify invokes rustc and runs the emitted program.";
const LIMIT: u64 = 8 * 1024 * 1024;
fn bounded(r: impl Read) -> Result<String, String> {
    let mut s = String::new();
    r.take(LIMIT + 1)
        .read_to_string(&mut s)
        .map_err(|_| "cannot read UTF-8 IR")?;
    if s.len() as u64 > LIMIT {
        return Err("module too large".into());
    }
    Ok(s)
}
fn input(path: &Path) -> Result<String, String> {
    let file = File::open(path).map_err(|_| "cannot open input")?;
    if file.metadata().map_err(|_| "cannot inspect input")?.len() > LIMIT {
        return Err("module too large".into());
    }
    if path.extension().is_none_or(|e| e != "bc") {
        return bounded(file);
    }
    decode(Command::new("llvm-dis").args(["-o", "-", "-"]).stdin(file))
}

fn linked(paths: &[String]) -> Result<String, String> {
    if paths.len() == 1 {
        return input(Path::new(&paths[0]));
    }
    if paths.len() > 128 {
        return Err("too many input modules".into());
    }
    let mut command = Command::new("llvm-link");
    command.args(["-S", "-o", "-"]).stdin(Stdio::null());
    let mut remaining = LIMIT;
    for path in paths {
        let absolute = fs::canonicalize(path).map_err(|_| "cannot open link input")?;
        let info = fs::metadata(&absolute).map_err(|_| "cannot inspect link input")?;
        if !info.is_file() {
            return Err("expected regular link input".into());
        }
        remaining = remaining
            .checked_sub(info.len())
            .ok_or("linked inputs too large")?;
        command.arg(absolute);
    }
    decode(&mut command)
}

// Never interpolate module identifiers, input paths or user options into TOML.
// An empty workspace isolates this package from a surrounding checkout.
const MANIFEST: &str = r#"[package]
name = "remelt_generated"
version = "0.0.0"
edition = "2024"
publish = false

[workspace]
"#;

fn write_new(path: &Path, text: impl AsRef<[u8]>) -> Result<(), String> {
    let mut file =
        File::create_new(path).map_err(|_| "cannot create output (choose a new file)")?;
    file.write_all(text.as_ref())
        .map_err(|_| "cannot write output".into())
}

fn write_buffer(path: &Path, data: &[u8]) -> Result<(), String> {
    let mut options = File::options();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .map_err(|_| "cannot create buffer output (choose a new file)")?
        .write_all(data)
        .map_err(|_| "cannot write buffer output".into())
}

fn read_buffer(path: &str) -> Result<Vec<u8>, String> {
    const MAX_BYTES: u64 = 16 * 1024 * 1024;
    let file = File::open(path).map_err(|_| "cannot open buffer")?;
    let info = file.metadata().map_err(|_| "cannot inspect buffer")?;
    if !info.is_file() {
        return Err("expected regular buffer file".into());
    }
    if info.len() > MAX_BYTES {
        return Err("buffer too large".into());
    }
    let mut bytes = Vec::with_capacity(info.len() as usize);
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read buffer")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("buffer too large".into());
    }
    Ok(bytes)
}

fn check_output(path: &Path, source: &str) -> Result<(), String> {
    let info = fs::symlink_metadata(path).map_err(|_| "cannot inspect output")?;
    if !info.is_file() {
        return Err("expected regular output file".into());
    }
    const STALE: &str = "generated Rust differs from output";
    if info.len() != source.len() as u64 {
        return Err(STALE.into());
    }
    let mut file = File::open(path).map_err(|_| "cannot open output")?;
    let mut buffer = [0u8; 8192];
    for chunk in source.as_bytes().chunks(buffer.len()) {
        let bytes = &mut buffer[..chunk.len()];
        file.read_exact(bytes).map_err(|_| "cannot read output")?;
        if bytes != chunk {
            return Err(STALE.into());
        }
    }
    if file
        .read(&mut buffer[..1])
        .map_err(|_| "cannot read output")?
        != 0
    {
        return Err(STALE.into());
    }
    Ok(())
}

fn emit_crate(dir: &Path, source: &str) -> Result<(), String> {
    fs::create_dir(dir).map_err(|_| "cannot create crate (choose a new directory)")?;
    let src = dir.join("src");
    fs::create_dir(&src).map_err(|_| "cannot create source directory")?;
    write_new(&src.join("lib.rs"), source)?;
    // Write the manifest last so failed source writes leave no buildable crate.
    write_new(&dir.join("Cargo.toml"), MANIFEST)
}

fn cli() -> Result<(), String> {
    let mut args = env::args_os()
        .skip(1)
        .map(|s| s.into_string().map_err(|_| "expected UTF-8 arguments"))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter();
    let first = args.next().ok_or(HELP)?;
    if matches!(first.as_str(), "--version" | "-V") {
        println!("remelt {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if matches!(first.as_str(), "--help" | "-h") {
        println!("{HELP}");
        return Ok(());
    }
    let (mode, path) = match first.as_str() {
        "run" | "verify" | "check" | "emit" => (first.as_str(), args.next().ok_or(HELP)?),
        _ => ("emit", first.clone()),
    };
    let mut paths = vec![path];
    let mut output = None;
    let mut compare = false;
    let mut output_format = None;
    let mut buffer = None;
    let mut buffer_out = None;
    let mut buffer_index = None;
    let mut optimize = false;
    let mut zero_malloc = false;
    let mut guest_globals = Vec::new();
    let mut fuel = 1_000_000;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "-o" if mode == "emit" && output.is_none() => output = Some(args.next().ok_or(HELP)?),
            "--check-output" if mode == "emit" && output.is_none() => {
                output = Some(args.next().ok_or(HELP)?);
                compare = true;
            }
            "--emit" if mode == "emit" && output_format.is_none() => {
                output_format = Some(match args.next().as_deref() {
                    Some("rust") => "rust",
                    Some("crate") => "crate",
                    Some("c-abi") => "c-abi",
                    _ => return Err("expected --emit rust, --emit crate or --emit c-abi".into()),
                });
            }
            "--link" => paths.push(args.next().ok_or(HELP)?),
            "--opt" => optimize = true,
            "--zero-malloc" => zero_malloc = true,
            "--guest-global" => guest_globals.push(args.next().ok_or(HELP)?),
            "--buffer" if matches!(mode, "run" | "verify") && buffer.is_none() => {
                buffer = Some(args.next().ok_or(HELP)?);
            }
            "--buffer-index" if matches!(mode, "run" | "verify") && buffer_index.is_none() => {
                buffer_index = Some(
                    args.next()
                        .ok_or(HELP)?
                        .parse::<usize>()
                        .map_err(|_| "invalid buffer index")?,
                );
            }
            "--buffer-out" if matches!(mode, "run" | "verify") && buffer_out.is_none() => {
                buffer_out = Some(args.next().ok_or(HELP)?);
            }
            "--fuel" if matches!(mode, "run" | "verify") => {
                fuel = args
                    .next()
                    .ok_or(HELP)?
                    .parse()
                    .map_err(|_| "invalid fuel")?
            }
            "--" if matches!(mode, "run" | "verify") => break,
            _ => return Err(HELP.into()),
        }
    }
    let output_format = output_format.unwrap_or("rust");
    if output_format != "rust" && (output.is_none() || compare) {
        return Err(format!("--emit {output_format} requires -o DIR"));
    }
    if buffer.is_none() && buffer_out.is_some() {
        return Err("--buffer-out requires --buffer".into());
    }
    if buffer.is_none() && buffer_index.is_some() {
        return Err("--buffer-index requires --buffer".into());
    }
    let index = buffer_index.unwrap_or(0);
    let ir = linked(&paths)?;
    let names: Vec<_> = guest_globals.iter().map(String::as_str).collect();
    let mut module = parser::parse_with_guest_globals(&ir, &names)?;
    if zero_malloc {
        opt::zero_malloc(&mut module);
    }
    if optimize && mode != "verify" {
        opt::promote(&mut module);
        opt::narrow_unsigned(&mut module);
        opt::fold(&mut module);
    }
    match mode {
        "check" => println!("{} functions", module.functions.len()),
        "run" | "verify" => {
            let name = args.next().unwrap_or_else(|| "main".into());
            let values = args
                .map(|arg| {
                    arg.parse::<u64>()
                        .map_err(|_| "expected unsigned argument bits")
                })
                .collect::<Result<Vec<_>, _>>()?;
            let mut bytes = buffer.as_deref().map(read_buffer).transpose()?;
            let initial = if mode == "verify" {
                bytes.clone()
            } else {
                None
            };
            let expected = match &mut bytes {
                Some(data) => {
                    interpreter::run_with_buffer_at(&module, &name, data, &values, fuel, index)?
                }
                None => interpreter::run(&module, &name, &values, fuel)?,
            };
            if mode == "verify" {
                if optimize {
                    opt::promote(&mut module);
                    opt::narrow_unsigned(&mut module);
                    opt::fold(&mut module);
                }
                verify::check(
                    &module,
                    &name,
                    &values,
                    fuel,
                    expected,
                    initial
                        .as_deref()
                        .zip(bytes.as_deref())
                        .map(|(a, b)| (index, a, b)),
                )?;
            }
            if let (Some(path), Some(data)) = (buffer_out, bytes) {
                write_buffer(Path::new(&path), &data)?;
            }
            println!("{expected}");
        }
        _ => {
            let source = if output_format == "c-abi" {
                codegen::generate_for_spans(&module)?
            } else {
                codegen::generate(&module)?
            };
            if let Some(out) = output {
                if compare {
                    check_output(Path::new(&out), &source)?;
                } else if output_format == "c-abi" {
                    abi::emit(Path::new(&out), &ir, &module, source)?;
                } else if output_format == "crate" {
                    emit_crate(Path::new(&out), &source)?;
                } else {
                    write_new(Path::new(&out), &source)?;
                }
            } else {
                std::io::stdout()
                    .lock()
                    .write_all(source.as_bytes())
                    .map_err(|_| "cannot write stdout")?
            }
        }
    }
    Ok(())
}
fn main() -> ExitCode {
    match cli() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("remelt: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod boundary_tests;
