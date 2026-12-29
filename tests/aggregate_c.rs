#![forbid(unsafe_code)]
#![cfg(all(target_endian = "little", target_pointer_width = "64"))]
//! Differential record, array and byte-alias execution against unmodified Clang IR.
use remelt::{Inst, codegen, interpreter, opt, parser};
use std::{env, fs, path::PathBuf, process::Command};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Scratch {
    fn run(&self, command: &mut Command) -> Vec<u8> {
        let r = command.current_dir(&self.0).output().unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        r.stdout
    }
}

const GUEST: &str = r#"
typedef unsigned char byte;
typedef unsigned short half;
typedef unsigned word;
struct packet { byte tag; word value; half count; };

word record(byte x, byte y) {
    struct packet s;
    s.tag = x;
    s.count = (half)(y * 257u);
    s.value = x * 0x01010101u;
    s.value ^= s.count;
    s.tag += y;
    return (s.value + s.tag) ^ ((word)s.count << 16);
}

word array(byte x, byte y) {
    half slots[3];
    slots[0] = (half)(x * 257u);
    slots[1] = (half)(y * 257u);
    slots[2] = slots[0] + slots[1];
    slots[1] ^= slots[2];
    return (word)slots[1] | ((word)slots[2] << 16);
}

#ifndef ONLY_PRIVATE
word overlap(byte x, byte y) {
    half slots[2];
    slots[0] = (half)(x * 257u);
    slots[1] = (half)(y * 257u);
    ((byte *)&slots[0])[1] = y;
    ((byte *)&slots[1])[0] ^= x;
    return (word)slots[0] | ((word)slots[1] << 16);
}

word update(struct packet *p, byte x, byte y) {
    p->tag += y;
    p->count ^= (half)(257u * x);
    p->value += (word)p->count;
    ((byte *)&p->value)[1] ^= y;
    return p->value ^ (word)p->tag;
}
#endif
"#;

const DRIVER: &str = r#"
#include <stddef.h>
#include <stdio.h>
typedef unsigned char byte;
typedef unsigned short half;
typedef unsigned word;
struct packet { byte tag; word value; half count; };
_Static_assert(sizeof(struct packet) == 12, "unexpected stride");
_Static_assert(offsetof(struct packet, value) == 4, "unexpected value field");
_Static_assert(offsetof(struct packet, count) == 8, "unexpected count field");
word record(byte,byte);
word array(byte,byte);
word overlap(byte,byte);
word update(struct packet *,byte,byte);
int main(void) {
    for (unsigned x=0; x<256; ++x) {
        for (unsigned y=0; y<256; ++y) {
            struct packet p;
            for (unsigned i=0; i<sizeof p; ++i) ((byte *)&p)[i] = 17*i+3;
            word values[] = {record(x,y),array(x,y),overlap(x,y),update(&p,x,y)};
            if (fwrite(values,sizeof values,1,stdout)!=1) return 1;
            if (fwrite(&p,sizeof p,1,stdout)!=1) return 1;
        }
    }
    return fflush(stdout)!=0;
}
"#;

const RUNNER: &str = r#"
fn main() {
    use std::io::Write;
    let mut rows = Vec::with_capacity(65536 * 28);
    for x in 0..256 {
        for y in 0..256 {
            let args = [x,y];
            let mut bytes = std::array::from_fn::<_,12,_>(|i| (17*i+3) as u8);
            for (name, cost) in ["record","array","overlap"].into_iter().zip(COSTS) {
                assert_eq!(run(name,&args,cost-1).unwrap_err(), "out of fuel");
                let v = run(name,&args,cost).unwrap();
                rows.extend_from_slice(&u32::try_from(v).unwrap().to_le_bytes());
            }
            let initial = bytes;
            assert_eq!(run_with_buffer("update",&mut bytes,&args,COSTS[3]-1).unwrap_err(), "out of fuel");
            assert_eq!(bytes, initial);
            let v = run_with_buffer("update",&mut bytes,&args,COSTS[3]).unwrap();
            rows.extend_from_slice(&u32::try_from(v).unwrap().to_le_bytes());
            rows.extend_from_slice(&bytes);
        }
    }
    let mut short = [17; 9];
    assert!(run_with_buffer("update", &mut short, &[1,2], 512).is_err());
    assert_eq!(short, [17; 9]);
    std::io::stdout().write_all(&rows).unwrap();
}
"#;

const NAMES: [&str; 4] = ["record", "array", "overlap", "update"];
fn costs(m: &remelt::Module) -> [u64; 4] {
    NAMES.map(|name| {
        let f = m.functions.iter().find(|f| f.name == name).unwrap();
        assert_eq!(f.blocks.len(), 1);
        f.blocks[0].len() as u64 + if name == "update" { 24 } else { 0 }
    })
}

fn interpret(m: &remelt::Module, native: &[u8], costs: [u64; 4]) {
    for (i, row) in native.as_chunks::<28>().0.iter().enumerate() {
        let args = [(i >> 8) as u64, (i & 255) as u64];
        let mut bytes = std::array::from_fn::<_, 12, _>(|j| (17 * j + 3) as u8);
        for ((name, cost), chunk) in NAMES
            .into_iter()
            .zip(costs)
            .zip(row[..16].as_chunks::<4>().0)
        {
            let expected = u32::from_le_bytes(*chunk);
            let actual = if name == "update" {
                let initial = bytes;
                assert_eq!(
                    interpreter::run_with_buffer(m, name, &mut bytes, &args, cost - 1).unwrap_err(),
                    "out of fuel"
                );
                assert_eq!(bytes, initial);
                interpreter::run_with_buffer(m, name, &mut bytes, &args, cost)
            } else {
                assert_eq!(
                    interpreter::run(m, name, &args, cost - 1).unwrap_err(),
                    "out of fuel"
                );
                interpreter::run(m, name, &args, cost)
            };
            assert_eq!(actual, Ok(u64::from(expected)), "{name} {args:?}");
        }
        assert_eq!(&bytes, &row[16..], "packet result for {args:?}");
    }
    // A short packet traps after the initial byte could already have changed.
    let mut short = [17; 9];
    assert!(interpreter::run_with_buffer(m, "update", &mut short, &[1, 2], 512).is_err());
    assert_eq!(short, [17; 9]);
}

#[test]
fn every_pair_matches_native_returns_and_packet_bytes() {
    let temp = Scratch(env::temp_dir().join(format!("remelt-records-{}", std::process::id())));
    fs::create_dir(&temp.0).unwrap();
    fs::write(temp.0.join("guest.c"), GUEST).unwrap();
    fs::write(temp.0.join("driver.c"), DRIVER).unwrap();
    let cc = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    // In a closed translation unit with only the disjoint local aggregates,
    // both the addresses and the allocation events can disappear.
    temp.run(Command::new(&cc).args([
        "-O0",
        "-DONLY_PRIVATE",
        "-S",
        "-emit-llvm",
        "guest.c",
        "-o",
        "private.ll",
    ]));
    let mut private =
        parser::parse(&fs::read_to_string(temp.0.join("private.ll")).unwrap()).unwrap();
    assert_eq!(private.functions.len(), 2);
    assert!(opt::promote(&mut private) > 0);
    assert!(
        !private
            .functions
            .iter()
            .flat_map(|f| f.blocks.iter().flatten())
            .any(|op| matches!(
                op,
                Inst::Alloca(..) | Inst::Gep(..) | Inst::Load(..) | Inst::Store(..)
            ))
    );
    assert!(
        !codegen::generate(&private)
            .unwrap()
            .contains("struct Machine")
    );
    let mut baseline = None;
    for level in ["-O0", "-O2"] {
        temp.run(Command::new(&cc).args([level, "-S", "-emit-llvm", "guest.c", "-o", "guest.ll"]));
        let mut link = Command::new(&cc);
        if cfg!(target_os = "linux") {
            link.arg("-fuse-ld=mold");
        }
        temp.run(link.args([level, "guest.ll", "driver.c", "-o", "native"]));
        let native = temp.run(&mut Command::new(temp.0.join("native")));
        assert_eq!(native.len(), 65536 * 28);
        assert!(
            baseline.get_or_insert_with(|| native.clone()) == &native,
            "Clang outputs differ"
        );
        let ir = fs::read_to_string(temp.0.join("guest.ll")).unwrap();
        let mut m = parser::parse(&ir).unwrap_or_else(|e| panic!("{level}: {e}"));
        let allocated = |name: &str, m: &remelt::Module| {
            m.functions
                .iter()
                .find(|f| f.name == name)
                .unwrap()
                .blocks
                .iter()
                .flatten()
                .any(|op| matches!(op, Inst::Alloca(..)))
        };
        let expected_costs = costs(&m);
        let overlap = |m: &remelt::Module| {
            format!(
                "{:?}",
                m.functions
                    .iter()
                    .find(|f| f.name == "overlap")
                    .unwrap()
                    .blocks
            )
        };
        let before = overlap(&m);
        for optimize in [false, true] {
            if optimize {
                opt::promote(&mut m);
                if level == "-O0" {
                    // A narrowed store overlaps a halfword. Reject the entire
                    // promotion plan, including earlier unrelated stack slots.
                    assert_eq!(overlap(&m), before);
                }
                opt::narrow_unsigned(&mut m);
                opt::fold(&mut m);
            }
            if level == "-O0" {
                for name in ["record", "array"] {
                    // The neighboring non-private functions can still observe
                    // allocation IDs across persistent calls.
                    assert!(allocated(name, &m));
                    let function = m.functions.iter().find(|f| f.name == name).unwrap();
                    let memory =
                        function.blocks.iter().flatten().any(|op| {
                            matches!(op, Inst::Load(..) | Inst::Store(..) | Inst::Gep(..))
                        });
                    assert_eq!(memory, !optimize, "{name} private field accesses");
                }
                assert!(allocated("overlap", &m));
                assert!(allocated("update", &m));
            }
            assert_eq!(costs(&m), expected_costs);
            interpret(&m, &native, expected_costs);
            let mut text = codegen::generate(&m).unwrap();
            text.push_str(&format!("\nconst COSTS:[u64;4]={expected_costs:?};\n"));
            text.push_str(RUNNER);
            fs::write(temp.0.join("check.rs"), text).unwrap();
            let mut rustc = Command::new("rustc");
            if cfg!(target_os = "linux") {
                rustc.args(["-C", "link-arg=-fuse-ld=mold"]);
            }
            temp.run(rustc.args([
                "--edition=2024",
                "-Dwarnings",
                "-O",
                "check.rs",
                "-o",
                "generated",
            ]));
            let actual = temp.run(&mut Command::new(temp.0.join("generated")));
            assert_eq!(actual.len(), native.len());
            if let Some(i) = native.iter().zip(actual).position(|(a, b)| *a != b) {
                panic!(
                    "{level} optimize={optimize}, pair ({},{}), row byte {}",
                    i / 28 / 256,
                    i / 28 % 256,
                    i % 28
                );
            }
        }
    }
}
