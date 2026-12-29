#![forbid(unsafe_code)]
//! Compare heap behavior to native execution of the very same Clang modules.
use remelt::{Inst, codegen, interpreter, opt, parser};
use std::{env, fmt::Write, fs, path::PathBuf, process::Command};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Workspace {
    fn run(&self, command: &mut Command) -> Vec<u8> {
        let result = command.current_dir(&self.0).output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    }
}

#[test]
fn heap_round_trip_matches_native_clang() {
    let dir = env::temp_dir().join(format!("remelt-heap-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let work = Workspace(dir);
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    // Keep heap operations observable even at high optimization levels. A
    // pointer returned from a child must survive both that return and growth.
    fs::write(
        work.0.join("heap.c"),
        r#"
#include <stdlib.h>
__attribute__((noinline)) unsigned *make_pair(unsigned x) {
    unsigned *p = calloc(2, sizeof(*p));
    if (p) p[0] = x;
    return p;
}
unsigned probe(unsigned x) {
    unsigned *p = make_pair(x);
    if (!p) return 0;
    unsigned *scratch = malloc(sizeof(*scratch));
    if (!scratch) { free(p); return 0; }
    *scratch = x * 13u + 17u;
    unsigned *grown = realloc(p, 3 * sizeof(*p));
    if (!grown) { free(scratch); free(p); return 0; }
    grown[2] = *scratch;
    free(scratch);
    unsigned value = (grown[0] ^ grown[2]) + grown[1];
    free(grown);
    return value;
}
"#,
    )
    .unwrap();
    fs::write(
        work.0.join("driver.c"),
        r#"
#include <stdio.h>
unsigned probe(unsigned);
int main(void) {
    for (unsigned i=0; i<256; ++i) printf("%u\n", probe(i * 2654435761u));
}
"#,
    )
    .unwrap();

    let mut driver = String::from("#![forbid(unsafe_code)]\n");
    let mut checks = String::new();
    let mut expected = Vec::new();
    for level in ["0", "1", "2", "3", "s", "z"] {
        work.run(Command::new(&clang).arg(format!("-O{level}")).args([
            "-fno-builtin",
            "-S",
            "-emit-llvm",
            "heap.c",
            "-o",
            "heap.ll",
        ]));
        let ir = fs::read_to_string(work.0.join("heap.ll")).unwrap();
        let mut module = parser::parse(&ir).unwrap_or_else(|e| panic!("-O{level}: {e}"));
        let mut allocators = [false; 4];
        for inst in module
            .functions
            .iter()
            .flat_map(|f| f.blocks.iter().flatten())
        {
            match inst {
                Inst::Malloc(..) => allocators[0] = true,
                Inst::Calloc(..) => allocators[1] = true,
                Inst::Realloc(..) => allocators[2] = true,
                Inst::Free(..) => allocators[3] = true,
                _ => {}
            }
        }
        assert_eq!(allocators, [true; 4], "allocator missing at -O{level}");
        let mut cc = Command::new(&clang);
        if cfg!(target_os = "linux") {
            cc.arg("-fuse-ld=mold");
        }
        work.run(cc.args(["heap.ll", "driver.c", "-o", "native"]));
        let native = work.run(&mut Command::new(work.0.join("native")));
        let values = String::from_utf8(native.clone()).unwrap();
        assert_eq!(values.lines().count(), 256);
        for (i, line) in (0u32..).zip(values.lines()) {
            let x = i.wrapping_mul(2654435761);
            assert_eq!(
                line.parse::<u32>().unwrap(),
                x ^ x.wrapping_mul(13).wrapping_add(17)
            );
        }

        for mode in ["default", "optimized"] {
            if mode == "optimized" {
                opt::promote(&mut module);
                opt::fold(&mut module);
            }
            let mut interpreted = String::new();
            for i in 0..256u32 {
                let x = u64::from(i.wrapping_mul(2654435761));
                let value = interpreter::run(&module, "probe", &[x], 2000).unwrap();
                writeln!(interpreted, "{value}").unwrap();
            }
            assert_eq!(
                interpreted.as_bytes(),
                native,
                "interpreter -O{level} {mode}"
            );
            let name = format!("heap_{level}_{mode}");
            let source = codegen::generate(&module).unwrap();
            fs::write(work.0.join(format!("{name}.rs")), source).unwrap();
            writeln!(driver, "mod {name};").unwrap();
            writeln!(checks, "check({name}::run);").unwrap();
            expected.extend_from_slice(&native);
        }
    }
    driver.push_str(
        r#"
fn check(run: fn(&str,&[u64],u64)->Result<u64,String>){
    for i in 0..256u32 {
        let x=u64::from(i.wrapping_mul(2654435761));
        println!("{}",run("probe",&[x],2000).unwrap());
    }
}
fn main() {
"#,
    );
    driver.push_str(&checks);
    driver.push_str("}\n");
    fs::write(work.0.join("driver.rs"), driver).unwrap();
    let mut rustc = Command::new("rustc");
    if cfg!(target_os = "linux") {
        rustc.args(["-C", "link-arg=-fuse-ld=mold"]);
    }
    work.run(rustc.args([
        "--edition=2024",
        "-Dwarnings",
        "driver.rs",
        "-o",
        "generated",
    ]));
    let actual = work.run(&mut Command::new(work.0.join("generated")));
    assert_eq!(actual, expected, "generated heap calls");
}
