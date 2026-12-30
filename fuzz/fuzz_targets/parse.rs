#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;
use remelt::{codegen, interpreter, opt, parser};

fuzz_target!(|input: &str| {
    let Ok(mut module) = parser::parse(input) else {
        return;
    };
    let _ = codegen::generate(&module);
    let Some(entry) = module.functions.first() else {
        return;
    };
    let name = entry.name.clone();
    let mut words = input.as_bytes().chunks(8).cycle();
    let args: Vec<u64> = (0..entry.args.len())
        .map(|_| {
            let mut word = [0; 8];
            if let Some(chunk) = words.next() {
                word[..chunk.len()].copy_from_slice(chunk);
            }
            u64::from_le_bytes(word)
        })
        .collect();
    let execute = |m: &remelt::Module| {
        let scalar = interpreter::run(m, &name, &args, 128);
        let mut data = [0u8; 32];
        let count = input.len().min(data.len());
        data[..count].copy_from_slice(&input.as_bytes()[..count]);
        let region = args
            .get(1..)
            .map(|tail| interpreter::run_with_buffer(m, &name, &mut data, tail, 128));
        (scalar, region, data)
    };
    let expected = execute(&module);
    opt::promote(&mut module);
    opt::narrow_unsigned(&mut module);
    opt::fold(&mut module);
    assert_eq!(execute(&module), expected);
    let _ = codegen::generate(&module);
});
