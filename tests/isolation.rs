#![forbid(unsafe_code)]
//! Host calls share a read-only module. Each guest invocation owns its globals.
use remelt::{codegen, interpreter, parser};
use std::{env, fs, process::Command};

const IR: &str = r#"
@state = internal global i8 37
define i8 @step(ptr %p) {
  %old = load i8, ptr @state
  %input = load i8, ptr %p
  %new = add i8 %old, %input
  store i8 %new, ptr @state
  %out = load i8, ptr @state
  store i8 %out, ptr %p
  ret i8 %out
}
"#;

// Compile the same host workload into the test and the standalone consumer.
macro_rules! workload {
    ($body:item) => {
        $body
        const WORKLOAD: &str = stringify!($body);
    };
}

workload! {
    fn exercise(invoke: impl Fn(&mut [u8], u64) -> Result<u64, String> + Sync) {
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for worker in 0..4u8 {
                let start = &start;
                let invoke = &invoke;
                scope.spawn(move || {
                    start.wait();
                    for round in 0..=255u8 {
                        let input = round.wrapping_add(worker.wrapping_mul(61));
                        let mut bytes = [input];
                        // One byte in, one global byte, seven instructions, one byte out.
                        // With nine units, both stores finish but copy-back fails.
                        assert_eq!(invoke(&mut bytes, 9), Err("out of fuel".into()));
                        assert_eq!(bytes, [input]);
                        let expected = input.wrapping_add(37);
                        assert_eq!(invoke(&mut bytes, 10), Ok(u64::from(expected)));
                        assert_eq!(bytes, [expected]);
                    }
                });
            }
        });
    }
}

#[test]
fn host_threads_isolate_guest_globals_fuel_and_buffer_commits() {
    let module = parser::parse(IR).unwrap();
    exercise(|bytes, fuel| interpreter::run_with_buffer(&module, "step", bytes, &[], fuel));
    let mut code = codegen::generate(&module).unwrap();
    code.push_str(WORKLOAD);
    code.push_str(
        r#"fn main() { exercise(|bytes, fuel| run_with_buffer("step", bytes, &[], fuel)); }"#,
    );
    let dir = env::temp_dir().join(format!("remelt-isolation-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let exe = dir.join(format!("probe{}", env::consts::EXE_SUFFIX));
    fs::write(dir.join("probe.rs"), code).unwrap();
    let mut compiler = Command::new("rustc");
    compiler
        .current_dir(&dir)
        .args(["--edition=2024", "-Dwarnings", "-Funsafe-code", "-O"]);
    if cfg!(target_os = "linux") {
        compiler.args(["-C", "link-arg=-fuse-ld=mold"]);
    }
    assert!(
        compiler
            .arg("probe.rs")
            .arg("-o")
            .arg(&exe)
            .status()
            .unwrap()
            .success()
    );
    let status = Command::new(exe).status().unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert!(status.success());
}
