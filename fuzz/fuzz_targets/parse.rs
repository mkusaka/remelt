#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &str| {
    if let Ok(module) = remelt::parser::parse(input) {
        let _ = remelt::codegen::generate(&module);
    }
});
