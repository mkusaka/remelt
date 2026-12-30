#![forbid(unsafe_code)]
use remelt::{codegen::generate_core, opt, parser::parse};
use std::{env, fs};
fn main() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    let [path, name] = args.as_slice() else {
        return Err("expected IR file and function name".into());
    };
    let mut module = parse(&fs::read_to_string(path).map_err(|e| e.to_string())?)?;
    opt::promote(&mut module);
    opt::narrow_unsigned(&mut module);
    opt::fold(&mut module);
    print!("{}", generate_core(&module, name)?);
    Ok(())
}
