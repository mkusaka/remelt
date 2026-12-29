#![forbid(unsafe_code)]
#[path = "driver/verify.rs"]
mod verify;
use remelt::{codegen, interpreter, opt, parser};
use std::{
    env,
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    process::{Command, ExitCode, Stdio},
};

const HELP:&str="remelt [check|run|verify|emit] INPUT.ll|INPUT.bc [--link MODULE]... [--emit rust|crate] [-o OUTPUT] [--opt] [--fuel N] [-- FUNCTION [U64 ...]]
Default command: emit. Generated source is written to stdout unless -o is supplied.
Crate output requires -o followed by a new directory name.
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

fn decode(command: &mut Command) -> Result<String, String> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "cannot start LLVM tool")?;
    let result = bounded(child.stdout.take().ok_or("missing LLVM output")?);
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|_| "LLVM tool failed")?;
    let s = result?;
    if !status.success() {
        return Err("invalid or incompatible LLVM inputs".into());
    }
    Ok(s)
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

fn write_new(path: &Path, text: &str) -> Result<(), String> {
    let mut file =
        File::create_new(path).map_err(|_| "cannot create output (choose a new file)")?;
    file.write_all(text.as_bytes())
        .map_err(|_| "cannot write output".into())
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
    let mut crate_output = None;
    let mut optimize = false;
    let mut fuel = 1_000_000;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "-o" if mode == "emit" && output.is_none() => output = Some(args.next().ok_or(HELP)?),
            "--emit" if mode == "emit" && crate_output.is_none() => {
                crate_output = Some(match args.next().as_deref() {
                    Some("rust") => false,
                    Some("crate") => true,
                    _ => return Err("expected --emit rust or --emit crate".into()),
                });
            }
            "--link" => paths.push(args.next().ok_or(HELP)?),
            "--opt" => optimize = true,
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
    let emit_package = crate_output.unwrap_or_default();
    if emit_package && output.is_none() {
        return Err("--emit crate requires -o DIR".into());
    }
    let mut module = parser::parse(&linked(&paths)?)?;
    if optimize && mode != "verify" {
        opt::promote(&mut module);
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
            let expected = interpreter::run(&module, &name, &values, fuel)?;
            if mode == "verify" {
                if optimize {
                    opt::promote(&mut module);
                    opt::fold(&mut module);
                }
                verify::check(&module, &name, &values, fuel, expected)?;
            }
            println!("{expected}");
        }
        _ => {
            let source = codegen::generate(&module)?;
            if let Some(out) = output {
                if emit_package {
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
