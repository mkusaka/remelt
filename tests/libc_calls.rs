#![forbid(unsafe_code)]
use remelt::{codegen, interpreter, opt, parser};
use std::{env, fs, path::PathBuf, process::Command};

struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Work {
    fn invoke(&self, cmd: &mut Command) -> Vec<u8> {
        let result = cmd.current_dir(&self.0).output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    }
}
#[test]
fn native_guest_and_generated_library_calls() {
    let root = env::temp_dir().join(format!("remelt-libc-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let w = Work(root);
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    fs::write(w.0.join("probe.c"),r#"
#include <string.h>
#include <strings.h>
unsigned long probe(unsigned x) {
 char a[8] = {'a','b','c',0,0,0,0,0};
 char b[8];
 memset(b,0x123,8);
 memcpy(b,a,4);
 memmove(b+1,b,4);
 a[2] = x;
 return strlen(a) + 8*strnlen(a,2) + 32*(memcmp(a,b,3)>0) + 64*(strcmp(a,b)>0) +128*(strncmp(a,b,1)==0)+256*(memchr(a, x, 3)!=0)+512*(strchr(a, 0)!=0)+1024*(bcmp(a,b,4)!=0)+2048*(b[6]==0x23)+4096*(memcmp(a+2,b+1,1)>0)+8192*(strchr(a,252)!=0)+16384*(memchr(a,252,3)!=0)+32768*(strncmp(a+2,b+1,1)<0)
     + 65536*(strrchr(a, x)==a+2)
     + 131072*(strrchr(a, 0)==a+3)
     + 262144*(strrchr(a, -4)==0)
     + 524288*(strrchr(a, 'a')==a);
}
"#).unwrap();
    fs::write(
        w.0.join("driver.c"),
        r#"
#include <stdio.h>
unsigned long probe(unsigned);
int main(void) { for(unsigned i=0;i<=255;i++) printf("%lu\n",probe(i)); }
"#,
    )
    .unwrap();
    for level in ["-O0", "-O2"] {
        w.invoke(Command::new(&clang).args([
            level,
            "-fno-builtin",
            "-S",
            "-emit-llvm",
            "probe.c",
            "-o",
            "probe.ll",
        ]));
        w.invoke(Command::new(&clang).args(["probe.ll", "driver.c", "-o", "native"]));
        let expected = w.invoke(&mut Command::new(w.0.join("native")));
        let mut m = parser::parse(&fs::read_to_string(w.0.join("probe.ll")).unwrap()).unwrap();
        assert_eq!(m.functions.len(), 13);
        for optimized in [false, true] {
            if optimized {
                opt::promote(&mut m);
                opt::narrow_unsigned(&mut m);
                opt::fold(&mut m);
            }
            for (x, v) in String::from_utf8_lossy(&expected).lines().enumerate() {
                assert_eq!(
                    interpreter::run(&m, "probe", &[x as u64], 10000).unwrap(),
                    v.parse::<u64>().unwrap()
                );
            }
            let mut src = codegen::generate(&m).unwrap();
            src.push_str(
                r#"fn main(){for x in 0..=255 {println!("{}",run("probe",&[x],10000).unwrap());}}"#,
            );
            fs::write(w.0.join("client.rs"), src).unwrap();
            w.invoke(Command::new("rustc").args([
                "--edition=2024",
                "-Funsafe-code",
                "-C",
                "link-arg=-fuse-ld=mold",
                "client.rs",
            ]));
            assert_eq!(w.invoke(&mut Command::new(w.0.join("client"))), expected);
        }
    }
}
#[test]
fn library_contracts() {
    let src = "define i64 @size(ptr %p) {\n %v = call i64 @strlen(ptr %p)\n ret i64 %v\n}\n";
    for bad in [
        "declare i32 @strlen(ptr)",
        "declare i64 @strlen(i64)",
        "declare i64 @strlen(ptr, ...)",
        "declare fastcc i64 @strlen(ptr)",
    ] {
        assert!(parser::parse(&format!("{src}{bad}")).is_err());
    }
    let m = parser::parse(&format!("{src}declare i64 @strlen(ptr)")).unwrap();
    assert!(interpreter::run_with_buffer(&m, "size", &mut [65; 16], &[], 5000).is_err());
    assert!(interpreter::run_with_buffer(&m, "size", &mut [0; 16], &[], 2).is_err());
    let own = parser::parse(&format!(
        "{src}define i64 @strlen(ptr %p) {{\n ret i64 17\n}}"
    ))
    .unwrap();
    assert_eq!(interpreter::run(&own, "size", &[0], 100).unwrap(), 17);
}

#[test]
fn last_match_includes_terminator_and_requires_complete_string() {
    let src = "define i64 @last(ptr %p, i32 %key) {
        %r = call ptr @strrchr(ptr %p, i32 %key)
        %missing = icmp eq ptr %r, null
        %addr = ptrtoint ptr %r to i64
        %base = ptrtoint ptr %p to i64
        %offset = sub i64 %addr, %base
        %result = select i1 %missing, i64 -1, i64 %offset
        ret i64 %result
    }";
    for bad in [
        "declare ptr @strrchr(ptr, i8)",
        "declare ptr @strrchr(ptr, i32, ...)",
        "declare i64 @strrchr(ptr, i32)",
    ] {
        assert!(parser::parse(&format!("{src}\n{bad}")).is_err());
    }
    let ir = format!("{src}\ndeclare ptr @strrchr(ptr, i32)");
    let m = parser::parse(&ir).unwrap();
    let search = |s: &mut [u8], key| interpreter::run_with_buffer(&m, "last", s, &[key], 5000);
    assert_eq!(search(&mut [0], 0), Ok(0));
    assert_eq!(search(&mut [0, 65], 65), Ok(u64::MAX));
    assert_eq!(search(&mut [65, 0, 65], 65), Ok(0));
    assert_eq!(search(&mut [65, 66, 65, 0], 65), Ok(2));
    assert_eq!(search(&mut [65, 66, 65, 0], 256), Ok(3));
    assert_eq!(search(&mut [255, 65, 255, 0], u64::MAX), Ok(2));
    assert!(search(&mut [65, 65], 65).is_err());
}

#[test]
fn guest_ordering_callbacks_match_native() {
    let root = env::temp_dir().join(format!("remelt-order-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let w = Work(root);
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    fs::write(
        w.0.join("order.c"),
        r#"
#include <stdlib.h>
static int compare(const void *a, const void *b) {
    int x = *(const int *)a, y = *(const int *)b;
    return (x > y) - (x < y);
}
static int descending(const void *a, const void *b) {
    return compare(b, a);
}
unsigned long probe(unsigned seed) {
    int data[17];
    unsigned n = seed % 18;
    unsigned state = seed;
    for (unsigned i = 0; i < n; i++) {
        state = state * 1103515245u + 12345u;
        data[i] = (int)((state >> 18) & 15) - 8;
    }
    int (*compare_fn)(const void *, const void *) = seed & 2 ? descending : compare;
    qsort(data, n, sizeof(int), compare_fn);
    unsigned long hash = 1;
    for (unsigned i = 0; i < n; i++) hash = hash * 31 + data[i];
    int key = (int)((seed >> 2) % 21) - 10;
    int *p = bsearch(&key, data, n, sizeof(int), compare_fn);
    return hash * 64 + (p ? *p + 10 : 0);
}
"#,
    )
    .unwrap();
    fs::write(
        w.0.join("driver.c"),
        r#"
#include <stdio.h>
unsigned long probe(unsigned);
int main(void) { for(unsigned i=0; i<72; i++) printf("%lu\n",probe(i)); }
"#,
    )
    .unwrap();
    for level in ["-O0", "-O2"] {
        w.invoke(Command::new(&clang).args([
            level,
            "-fno-builtin",
            "-fno-vectorize",
            "-fno-slp-vectorize",
            "-S",
            "-emit-llvm",
            "order.c",
            "-o",
            "order.ll",
        ]));
        w.invoke(Command::new(&clang).args(["order.ll", "driver.c", "-o", "native"]));
        let expected = w.invoke(&mut Command::new(w.0.join("native")));
        let mut m = parser::parse(&fs::read_to_string(w.0.join("order.ll")).unwrap()).unwrap();
        if level == "-O2" {
            opt::promote(&mut m);
            opt::narrow_unsigned(&mut m);
            opt::fold(&mut m);
        }
        assert!(interpreter::run(&m, "probe", &[17], 100).is_err());
        for (x, v) in String::from_utf8_lossy(&expected).lines().enumerate() {
            assert_eq!(
                interpreter::run(&m, "probe", &[x as u64], 100000).unwrap(),
                v.parse::<u64>().unwrap(),
                "{level} seed {x}"
            );
        }
        let mut src = codegen::generate(&m).unwrap();
        src.push_str(r#"fn main(){assert!(run("probe",&[17],100).is_err());for x in 0..72 {println!("{}",run("probe",&[x],100000).unwrap());}}"#);
        fs::write(w.0.join("client.rs"), src).unwrap();
        w.invoke(Command::new("rustc").args([
            "--edition=2024",
            "-Funsafe-code",
            "-C",
            "link-arg=-fuse-ld=mold",
            "client.rs",
        ]));
        assert_eq!(w.invoke(&mut Command::new(w.0.join("client"))), expected);
    }
}

#[test]
fn ordering_checks_ranges_comparators_and_records() {
    let source = r#"
declare void @qsort(ptr, i64, i64, ptr)
declare ptr @bsearch(ptr, ptr, i64, i64, ptr)
define i32 @cmp(ptr %a, ptr %b) {
  %a8 = load i8, ptr %a
  %b8 = load i8, ptr %b
  %x = zext i8 %a8 to i32
  %y = zext i8 %b8 to i32
  %v = sub i32 %x, %y
  ret i32 %v
}
define i64 @ordered(ptr %array, i64 %n, i64 %width) {
  call void @qsort(ptr %array, i64 %n, i64 %width, ptr @cmp)
  %key = alloca i8
  store i8 200, ptr %key
  %p = call ptr @bsearch(ptr %key, ptr %array, i64 %n, i64 %width, ptr @cmp)
  %missing = icmp eq ptr %p, null
  %a = ptrtoint ptr %array to i64
  %b = ptrtoint ptr %p to i64
  %dist = sub i64 %b, %a
  %result = select i1 %missing, i64 -1, i64 %dist
  ret i64 %result
}
"#;
    for bad in [
        source.replace(
            "declare void @qsort(ptr, i64",
            "declare void @qsort(ptr, i32",
        ),
        source.replace("declare ptr @bsearch", "declare i64 @bsearch"),
    ] {
        assert!(parser::parse(&bad).is_err());
    }
    let m = parser::parse(source).unwrap();
    let mut data = [255, 8, 9, 200, 5, 6, 1, 2, 3];
    let run =
        |bytes: &mut [u8], n, w| interpreter::run_with_buffer(&m, "ordered", bytes, &[n, w], 10000);
    assert_eq!(run(&mut data, 0, 3), Ok(u64::MAX));
    assert_eq!(run(&mut data, 1, 3), Ok(u64::MAX));
    assert_eq!(run(&mut data, 3, 3), Ok(3));
    assert_eq!(data, [1, 2, 3, 200, 5, 6, 255, 8, 9]);
    for (n, w) in [(3, 0), (2, u64::MAX), (u64::MAX, 1), (4, 3)] {
        assert!(run(&mut data, n, w).is_err());
    }
    assert!(interpreter::run(&m, "qsort", &[0, 2, 1, 0], 1000).is_err());
    assert!(interpreter::run(&m, "bsearch", &[0, 0, 1, 1, 0], 1000).is_err());
}
