#![forbid(unsafe_code)]
use remelt::{codegen, interpreter, opt, parser};
use std::{
    env,
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    process::{Command, ExitCode, Stdio},
};

const HELP:&str="remelt [check|run|emit] INPUT.ll|INPUT.bc [-o OUTPUT.rs] [--opt] [--fuel N] [-- FUNCTION [U64 ...]]
Default command: emit. Generated source is written to stdout unless -o is supplied.
Bitcode requires llvm-dis in PATH. Only use trusted bitcode.";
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
    let mut child = Command::new("llvm-dis")
        .args(["-o", "-", "-"])
        .stdin(file)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "cannot start llvm-dis")?;
    let result = bounded(child.stdout.take().ok_or("missing llvm-dis stdout")?);
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|_| "llvm-dis failed")?;
    let s = result?;
    if !status.success() {
        return Err("invalid or incompatible bitcode".into());
    }
    Ok(s)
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
        "run" | "check" | "emit" => (first.as_str(), args.next().ok_or(HELP)?),
        _ => ("emit", first.clone()),
    };
    let mut output = None;
    let mut optimize = false;
    let mut fuel = 1_000_000;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "-o" if mode == "emit" && output.is_none() => output = Some(args.next().ok_or(HELP)?),
            "--opt" => optimize = true,
            "--fuel" if mode == "run" => {
                fuel = args
                    .next()
                    .ok_or(HELP)?
                    .parse()
                    .map_err(|_| "invalid fuel")?
            }
            "--" if mode == "run" => break,
            _ => return Err(HELP.into()),
        }
    }
    let mut module = parser::parse(&input(Path::new(&path))?)?;
    if optimize {
        opt::promote(&mut module);
        opt::fold(&mut module);
    }
    match mode {
        "check" => println!("{} functions", module.functions.len()),
        "run" => {
            let name = args.next().unwrap_or_else(|| "main".into());
            let values = args
                .map(|arg| {
                    arg.parse::<u64>()
                        .map_err(|_| "expected unsigned argument bits")
                })
                .collect::<Result<Vec<_>, _>>()?;
            println!("{}", interpreter::run(&module, &name, &values, fuel)?);
        }
        _ => {
            let source = codegen::generate(&module)?;
            if let Some(out) = output {
                let mut file = fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(out)
                    .map_err(|_| "cannot create output (choose a new file)")?;
                file.write_all(source.as_bytes())
                    .map_err(|_| "cannot write output")?;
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
