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

#[test]
fn decimal_bits_and_consumed_prefix_match_native_c() {
    let root = env::temp_dir().join(format!("remelt-strtod-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let w = Work(root);
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    fs::write(
        w.0.join("decimal.c"),
        r#"
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
uint64_t probe(const char *input, unsigned offset) {
    char *end;
    double x = strtod(input, &end);
    uint64_t bits;
    memcpy(&bits, &x, sizeof(bits));
    return offset ? (uint64_t)(end - input) : bits;
}
"#,
    )
    .unwrap();
    fs::write(
        w.0.join("main.c"),
        r#"
#include <inttypes.h>
#include <stdio.h>
uint64_t probe(const char *, unsigned);
int main(int argc, char **argv) {
    for (int i = 1; i < argc; i++) {
        for (unsigned k = 0; k < 2; k++) printf("%" PRIu64 "\n", probe(argv[i], k));
    }
}
"#,
    )
    .unwrap();
    let cases = [
        "",
        " ",
        "  -.",
        "+",
        "e5",
        "++2",
        "  0",
        "-0.000e9999",
        "0e-9999",
        "\t\x0b\x0c\r\n -.25E+2]",
        "2.",
        "1.e-1",
        "0.125",
        "7e",
        "-2E+!",
        "1,25",
        "12.34.5",
        "3.14e01e2",
        "1e309",
        "-1e999",
        "1e-999",
        "-2e-324",
        "-9E1234567890e1",
        "1e-308",
        "5e-324",
        "9007199254740993",
        "1.7976931348623157e308",
        "1.00000000000000011102230246251565404236316680908203125",
    ];
    w.invoke(Command::new(&clang).args([
        "-O2",
        "-S",
        "-emit-llvm",
        "decimal.c",
        "-o",
        "decimal.ll",
    ]));
    w.invoke(Command::new(&clang).args(["decimal.ll", "main.c", "-o", "native"]));
    let expected = w.invoke(Command::new(w.0.join("native")).args(cases));
    let mut m = parser::parse(&fs::read_to_string(w.0.join("decimal.ll")).unwrap()).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut m);
            opt::narrow_unsigned(&mut m);
            opt::fold(&mut m);
        }
        let mut values = std::str::from_utf8(&expected).unwrap().lines();
        for text in cases {
            for k in 0..2 {
                let mut input = text.as_bytes().to_vec();
                input.push(0);
                assert_eq!(
                    interpreter::run_with_buffer(&m, "probe", &mut input, &[k], 5000),
                    Ok(values.next().unwrap().parse().unwrap()),
                    "{text:?}, selector {k}"
                );
            }
        }
        assert!(values.next().is_none());
        let mut src = codegen::generate(&m).unwrap();
        src.push_str(&format!("fn main() {{ for text in {cases:?} {{"));
        src.push_str(
            r#"for k in 0..2 {
                let mut input = text.as_bytes().to_vec();
                input.push(0);
                println!("{}", run_with_buffer("probe", &mut input, &[k], 5000).unwrap());
            }
        }}"#,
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

#[test]
fn decimal_signature_limits_and_checked_memory() {
    let src = "define double @parse(ptr %p) {
        %x = call double @strtod(ptr %p, ptr null)
        ret double %x
    }\n";
    for bad in [
        "declare float @strtod(ptr, ptr)",
        "declare double @strtod(ptr, i64)",
        "declare double @strtod(ptr, ptr, ...)",
    ] {
        assert!(parser::parse(&format!("{src}{bad}")).is_err());
    }
    let m = parser::parse(&format!("{src}declare double @strtod(ptr, ptr)")).unwrap();
    let parse = |s: &mut [u8]| interpreter::run_with_buffer(&m, "parse", s, &[], 500000);
    assert_eq!(parse(&mut [b'-', b'0', 0]), Ok((-0.0_f64).to_bits()));
    for (s, expected) in [
        ("1e309", f64::INFINITY),
        ("-1e999", f64::NEG_INFINITY),
        ("1e-999", 0.0),
        ("-2e-324", -0.0),
    ] {
        assert_eq!(
            parse(&mut format!("{s}\0").into_bytes()),
            Ok(expected.to_bits())
        );
    }
    for s in ["+Inf", " -INFINITY", "NaN(1)", "-0X1.8p-1"] {
        assert_eq!(
            parse(&mut format!("{s}\0").into_bytes()),
            Err("unsupported strtod syntax".into())
        );
    }
    assert!(parse(&mut [49]).is_err());
    assert!(interpreter::run(&m, "parse", &[0], 5000).is_err());
    let mut long = vec![b'0'; 65536];
    long.push(0);
    assert_eq!(parse(&mut long), Ok(0));
    long.insert(0, b'1');
    assert_eq!(parse(&mut long), Err("strtod input limit".into()));
    let mut data = [b'3', 0];
    let end = [
        interpreter::RegionArg::Offset(0),
        interpreter::RegionArg::Offset(1),
    ];
    assert!(interpreter::run_with_region(&m, "strtod", &mut data, &end, 5000).is_err());
    assert_eq!(data, [b'3', 0]);
}

#[test]
fn decimal_reads_initialized_guest_bytes_and_spends_fuel() {
    let m = parser::parse(
        r#"
@text = private constant [33 x i8] c"00000000000000000000000000000001\00"
declare double @strtod(ptr, ptr)
define double @read() {
  %x = call double @strtod(ptr @text, ptr null)
  ret double %x
}
define double @readonly_end() {
  %x = call double @strtod(ptr @text, ptr @text)
  ret double %x
}
define double @missing_nul() {
  %p = alloca i64
  store i8 49, ptr %p
  %x = call double @strtod(ptr %p, ptr null)
  ret double %x
}"#,
    )
    .unwrap();
    assert_eq!(
        interpreter::run(&m, "read", &[], 500),
        Ok(1.0_f64.to_bits())
    );
    assert_eq!(
        interpreter::run(&m, "read", &[], 60),
        Err("out of fuel".into())
    );
    assert!(interpreter::run(&m, "readonly_end", &[], 500).is_err());
    assert_eq!(
        interpreter::run(&m, "missing_nul", &[], 500),
        Err("uninitialized byte".into())
    );
}

#[test]
fn numeric_io_constant_version_triplet() {
    let ir = r#"target triple = "x86_64-pc-linux-gnu"
@fmt = private constant [9 x i8] c"%i.%i.%i\00"
declare i32 @sprintf(ptr, ptr, ...)
define i32 @version(ptr %out, i32 %dynamic) {
  %n = call i32 (ptr, ptr, ...) @sprintf(ptr %out, ptr @fmt, i32 1, i32 7, i32 19)
  ret i32 %n
}"#;
    for (parts, expected) in [
        ("i32 1, i32 7, i32 19", "1.7.19"),
        (
            "i32 -2147483648, i32 0, i32 2147483647",
            "-2147483648.0.2147483647",
        ),
    ] {
        let m = parser::parse(&ir.replace("i32 1, i32 7, i32 19", parts)).unwrap();
        let mut buf = [0xcd; 32];
        let n = expected.len();
        assert_eq!(
            interpreter::run_with_buffer(&m, "version", &mut buf, &[5], 500),
            Ok(n as u64)
        );
        assert_eq!(&buf[..n], expected.as_bytes());
        assert_eq!(&buf[n..n + 2], &[0, 0xcd]);
        assert!(interpreter::run_with_buffer(&m, "version", &mut buf[..n], &[5], 500).is_err());
    }
    let literal = ir
        .replace("[9 x i8]", "[5 x i8]")
        .replace("%i.%i.%i", "null");
    assert!(parser::parse(&literal).is_err());
    let m = parser::parse(&literal.replace(", i32 1, i32 7, i32 19", "")).unwrap();
    let mut out = [0xcd; 6];
    assert_eq!(
        interpreter::run_with_buffer(&m, "version", &mut out, &[0], 500),
        Ok(4)
    );
    assert_eq!(&out, b"null\0\xcd");
    for suffix in ["", ", i32 %dynamic", ", i64 19", ", i32 19, i32 20"] {
        assert!(parser::parse(&ir.replace(", i32 19", suffix)).is_err());
    }
}

#[test]
fn numeric_io_matches_native_c() {
    let root = env::temp_dir().join(format!("remelt-number-io-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let w = Work(root);
    let clang = env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    fs::write(
        w.0.join("probe.c"),
        r#"
#include <stdio.h>
#include <stdint.h>
#include <string.h>
uint64_t probe(char *out, uint64_t bits, unsigned mode) {
    double x;
    int len;
    memcpy(&x,&bits,8);
    if (mode == 0) len=sprintf(out,"%d",(int32_t)bits);
    else if (mode == 1) len=sprintf(out,"u%04x",(unsigned)bits);
    else if (mode == 4) len=sprintf(out,"%.4x",(unsigned)bits);
    else if (mode == 5) len=sprintf(out,"%.4X",(unsigned)bits);
    else if (mode == 2) len=sprintf(out,"%1.15g",x);
    else len=sprintf(out,"%1.17g",x);
    out[31]=(char)len;
    if (mode < 2 || mode >= 4) return 0;
    double y;
    if (sscanf(out,"%lg",&y) != 1) return 1;
    memcpy(&bits,&y,8);
    return bits;
}
"#,
    )
    .unwrap();
    fs::write(
        w.0.join("main.c"),
        r#"
#include <stdint.h>
#include <stdio.h>
#include <string.h>
uint64_t probe(char *, uint64_t, unsigned);
static void check(uint64_t bits) {
    for (unsigned mode = 0; mode < 6; ++mode) {
        char buf[32];
        memset(buf, 0xcd, sizeof(buf));
        uint64_t out = probe(buf, bits, mode);
        fwrite(&bits,8,1,stdout);
        fwrite(&mode,4,1,stdout);
        fwrite(&out,8,1,stdout);
        fwrite(buf,32,1,stdout);
    }
}
int main(void) {
    const double cases[] = {0.0,-0.0,1e-4,1e-5,1e14,1e15,1e16,1e17,
        9.999999999999999e-5,1.2345678901234567,5e-324,1e-308,1e308};
    for (unsigned i=0;i<sizeof(cases)/sizeof(*cases);i++) {
        uint64_t bits;
        memcpy(&bits,cases+i,8);
        check(bits);
    }
    check(0x80000000);
    check(0xffffffff);
    check(0x1f);
    uint64_t x=17;
    for (unsigned i=0;i<1024;i++) {
        x=x*6364136223846793005ULL+1;
        check(x & ~(1ULL<<52));
    }
    return ferror(stdout);
}
"#,
    )
    .unwrap();
    // Keep distinct call sites. Clang may otherwise select a format pointer dynamically.
    w.invoke(Command::new(&clang).args(["-O0", "-S", "-emit-llvm", "probe.c", "-o", "probe.ll"]));
    w.invoke(Command::new(&clang).args(["probe.ll", "main.c", "-o", "native"]));
    let answers = w.invoke(&mut Command::new(w.0.join("native")));
    // bits, mode, scanned bits, then 32 output bytes including NUL, padding and length.
    assert_eq!(answers.len(), 1040 * 6 * 52);
    fs::write(w.0.join("answers"), &answers).unwrap();
    let mut m = parser::parse(&fs::read_to_string(w.0.join("probe.ll")).unwrap()).unwrap();
    for optimized in [false, true] {
        if optimized {
            opt::promote(&mut m);
            opt::narrow_unsigned(&mut m);
            opt::fold(&mut m);
        }
        for row in answers.as_chunks::<52>().0 {
            let bits = u64::from_le_bytes(row[..8].try_into().unwrap());
            let mode = u32::from_le_bytes(row[8..12].try_into().unwrap()) as u64;
            let mut out = [0xcd; 32];
            let value =
                interpreter::run_with_buffer(&m, "probe", &mut out, &[bits, mode], 10000).unwrap();
            assert_eq!(out, &row[20..], "{bits:x}, mode {mode}");
            assert_eq!(value.to_le_bytes(), &row[12..20]);
        }
        let mut src = codegen::generate(&m).unwrap();
        src.push_str(
            r#"
fn main() {
    for row in std::fs::read("answers").unwrap().as_chunks::<52>().0 {
        let bits = u64::from_le_bytes(row[..8].try_into().unwrap());
        let mode = u32::from_le_bytes(row[8..12].try_into().unwrap()) as u64;
        let mut out = [0xcd;32];
        let value = run_with_buffer("probe",&mut out,&[bits,mode],10000).unwrap();
        assert_eq!(out,&row[20..],"{bits:x}, mode {mode}");
        assert_eq!(value.to_le_bytes(), &row[12..20]);
    }
}
"#,
        );
        fs::write(w.0.join("client.rs"), src).unwrap();
        w.invoke(Command::new("rustc").args([
            "--edition=2024",
            "-Funsafe-code",
            "-C",
            "link-arg=-fuse-ld=mold",
            "client.rs",
        ]));
        w.invoke(&mut Command::new(w.0.join("client")));
    }
}

#[test]
fn numeric_io_requires_exact_formats_signatures_and_checked_storage() {
    let ir = r#"target triple = "x86_64-pc-linux-gnu"
@fmt = private constant [3 x i8] c"%d\00"
declare i32 @sprintf(ptr, ptr, ...)
define i32 @print(ptr %out) {
  %n = call i32 (ptr, ptr, ...) @sprintf(ptr %out, ptr @fmt, i32 -1)
  ret i32 %n
}"#;
    let m = parser::parse(ir).unwrap();
    let mut short = [1; 2];
    assert!(interpreter::run_with_buffer(&m, "print", &mut short, &[], 500).is_err());
    assert_eq!(short, [1; 2]);
    for (from, to) in [
        ("ptr @fmt", "ptr %out"),
        ("%d", "%n"),
        ("i32 -1", "i64 -1"),
        ("i32 -1", "i32 -1, i32 0"),
        ("declare i32", "declare i64"),
        ("declare i32 @sprintf(ptr, ptr, ...)", ""),
        ("ptr, ptr, ...) @sprintf", "ptr, i64, ...) @sprintf"),
        ("call i32", "call fastcc i32"),
        ("x86_64-pc-linux-gnu", "x86_64-pc-windows-msvc"),
    ] {
        assert!(parser::parse(&ir.replace(from, to)).is_err(), "{to}");
    }
    let scan = r#"target triple = "x86_64-pc-linux-gnu"
@fmt = private constant [4 x i8] c"%lg\00"
declare i32 @sscanf(ptr, ptr, ...)
define i32 @scan(ptr %input, ptr %output) {
  %n = call i32 (ptr, ptr, ...) @sscanf(ptr %input, ptr @fmt, ptr %output)
  ret i32 %n
}"#;
    let m = parser::parse(scan).unwrap();
    for (s, n) in [("", u32::MAX as u64), (" \t", u32::MAX as u64), ("xyz", 0)] {
        assert_eq!(
            interpreter::run_with_buffer(&m, "scan", &mut format!("{s}\0").into_bytes(), &[0], 500),
            Ok(n)
        );
    }
    assert!(interpreter::run_with_buffer(&m, "scan", &mut [49, 0], &[0], 500).is_err());
}

#[test]
fn c_locale_tables_cover_signed_bytes_and_eof_without_host_pointers() {
    let ir = r#"target triple = "x86_64-pc-linux-gnu"
declare ptr @__ctype_tolower_loc()
define i32 @lower(i32 %index) {
  %cell = call ptr @__ctype_tolower_loc()
  %base = load ptr, ptr %cell
  %entry = getelementptr i32, ptr %base, i32 %index
  %value = load i32, ptr %entry
  ret i32 %value
}"#;
    let direct = parser::parse(
        "declare i32 @tolower(i32)
define i32 @lower(i32 %n) {
  %x = call i32 @tolower(i32 %n)
  ret i32 %x
}",
    )
    .unwrap();
    let mut m = parser::parse(ir).unwrap();
    for _ in 0..2 {
        for i in -128i32..256 {
            let expected = match i {
                -1 => u32::MAX,
                -128..=-2 => (i + 256) as u32,
                65..=90 => (i + 32) as u32,
                _ => i as u32,
            };
            if i >= -1 {
                assert_eq!(
                    interpreter::run(&direct, "lower", &[u64::from(i as u32)], 2048),
                    Ok(u64::from(expected))
                );
            }
            assert_eq!(
                interpreter::run(&m, "lower", &[u64::from(i as u32)], 2048),
                Ok(u64::from(expected))
            );
        }
        for i in [-129i32, 256] {
            assert!(interpreter::run(&m, "lower", &[u64::from(i as u32)], 2048).is_err());
        }
        opt::fold(&mut m);
    }
    let write = ir.replace(
        "%value = load i32, ptr %entry",
        "store i32 0, ptr %entry\n  %value = load i32, ptr %entry",
    );
    assert!(interpreter::run(&parser::parse(&write).unwrap(), "lower", &[65], 2048).is_err());
    assert!(parser::parse(&ir.replace("linux-gnu", "linux-musl")).is_err());
    let huge = format!("{ir}\n@big = internal global [1048576 x i8] zeroinitializer");
    assert!(parser::parse(&huge).unwrap_err().contains("global budget"));
}

#[test]
fn strcpy_stops_after_the_terminator_and_returns_the_original_destination() {
    let ir = r#"declare ptr @strcpy(ptr, ptr)
@text = private constant [5 x i8] c"A\FF\00ZZ"
define i1 @copy(ptr %out) {
  %result = call ptr @strcpy(ptr %out, ptr @text)
  %same = icmp eq ptr %out, %result
  ret i1 %same
}"#;
    let m = parser::parse(ir).unwrap();
    let mut data = [23; 5];
    assert_eq!(
        interpreter::run_with_buffer(&m, "copy", &mut data, &[], 256),
        Ok(1)
    );
    assert_eq!(data, [65, 255, 0, 23, 23]);
    assert!(interpreter::run_with_buffer(&m, "copy", &mut data[..2], &[], 256).is_err());
}

#[test]
fn libm_remainder_uses_truncation_and_preserves_signed_zero() {
    for (name, ty) in [("fmod", "double"), ("fmodf", "float")] {
        let src = format!(
            "define {ty} @rem({ty} %x, {ty} %y) {{
            %r = call {ty} @{name}({ty} %x, {ty} %y)
            ret {ty} %r
        }}\ndeclare {ty} @{name}({ty}, {ty})"
        );
        assert!(parser::parse(&src.replace(&format!(", {ty})"), ", i64)")).is_err());
        let m = parser::parse(&src).unwrap();
        let bits = |v: f64| {
            if ty == "double" {
                v.to_bits()
            } else {
                u64::from((v as f32).to_bits())
            }
        };
        for (x, y, r) in [
            (-5.5, 2., -1.5),
            (5.5, -2., 1.5),
            (-4., 2., -0.),
            (2., f64::INFINITY, 2.),
        ] {
            assert_eq!(
                interpreter::run(&m, "rem", &[bits(x), bits(y)], 64),
                Ok(bits(r))
            );
        }
    }
}

#[test]
fn reject_set_scan_stops_before_an_unneeded_read() {
    let ir = "declare i64 @strcspn(ptr, ptr)
    define i64 @probe(ptr %text, i64 %offset) {
        %set = getelementptr i8, ptr %text, i64 %offset
        %n = call i64 @strcspn(ptr %text, ptr %set)
        ret i64 %n
    }";
    let mut module = parser::parse(ir).unwrap();
    for _ in 0..2 {
        for (source, reject) in [
            (&b"abc"[..], &b""[..]),
            (b"", b"a"),
            (b"hello", b"oxl"),
            (b"aba", b"bbb"),
            (b"\xff\x80z", b"\x80"),
        ] {
            let expected = source.iter().take_while(|c| !reject.contains(c)).count();
            let mut bytes = [source, &[0], reject, &[0]].concat();
            let original = bytes.clone();
            assert_eq!(
                interpreter::run_with_buffer(
                    &module,
                    "probe",
                    &mut bytes,
                    &[source.len() as u64 + 1],
                    5000
                ),
                Ok(expected as u64)
            );
            assert_eq!(bytes, original);
        }
        assert!(
            interpreter::run_with_buffer(&module, "probe", &mut [97, 0, 122], &[2], 5000).is_err()
        );
        assert!(interpreter::run_with_buffer(&module, "probe", &mut [1; 32], &[16], 2).is_err());
        opt::fold(&mut module);
    }
    assert!(parser::parse(&ir.replace("declare i64", "declare i32")).is_err());
}

#[test]
fn c_locale_classification_is_bounded_and_separate_from_lowercase() {
    let ir = r#"target triple = "x86_64-pc-linux-gnu"
declare ptr @__ctype_b_loc()
define i16 @class(i32 %index) {
  %cell = call ptr @__ctype_b_loc()
  %base = load ptr, ptr %cell
  %entry = getelementptr i16, ptr %base, i32 %index
  %value = load i16, ptr %entry
  ret i16 %value
}"#;
    let both = format!("{ir}\ndeclare ptr @__ctype_tolower_loc()");
    for input in [ir, &both] {
        let mut m = parser::parse(input).unwrap();
        for _ in 0..2 {
            for (i, bits) in [
                (-128i32, 0),
                (-1, 0),
                (0, 2),
                (9, 0x2003),
                (11, 0x2002),
                (32, 0x6001),
                (33, 0xc004),
                (48, 0xd808),
                (65, 0xd508),
                (103, 0xc608),
                (127, 2),
                (128, 0),
                (255, 0),
            ] {
                assert_eq!(
                    interpreter::run(&m, "class", &[u64::from(i as u32)], 4096),
                    Ok(bits)
                );
            }
            for i in [-129i32, 256] {
                assert!(interpreter::run(&m, "class", &[u64::from(i as u32)], 4096).is_err());
            }
            opt::fold(&mut m);
        }
    }
    let write = ir.replace("%value = load", "store i16 0, ptr %entry\n  %value = load");
    assert!(interpreter::run(&parser::parse(&write).unwrap(), "class", &[9], 4096).is_err());
    assert!(parser::parse(&ir.replace("linux-gnu", "linux-musl")).is_err());
    assert!(parser::parse(&ir.replace("declare ptr", "declare i32")).is_err());
    let huge = format!("{both}\n@big = internal global [1047000 x i8] zeroinitializer");
    assert!(parser::parse(&huge).unwrap_err().contains("global budget"));
}

#[test]
fn string_disjointness_does_not_expose_address_order() {
    let ir = include_str!("intervals.ll");
    for (a, b, expected) in [
        ("@a", "@b", 1),
        ("@b", "@a", 1),
        ("@a", "@a", 0),
        ("@a", "getelementptr (i8, ptr @a, i64 2)", 0),
    ] {
        let source = ir.replace("ptr @a, ptr @b", &format!("ptr {a}, ptr {b}"));
        let mut m = parser::parse(&source).unwrap();
        for _ in 0..2 {
            assert_eq!(interpreter::run(&m, "probe", &[], 10000), Ok(expected));
            opt::fold(&mut m);
        }
    }
    for source in [
        ir.replace("ret i1 %ok", "ret i1 %x"),
        ir.replace("ret i1 %ok", "ret i1 %y"),
        ir.replace("i1 true", "i1 false"),
        ir.replace("i64 %m", "i64 %n"),
        ir.replace("ult ptr %eb, %a", "ult ptr %eb, %b"),
    ] {
        let m = parser::parse(&source).unwrap();
        assert_eq!(
            interpreter::run(&m, "probe", &[], 10000),
            Err("unsupported guest pointer ordering".into())
        );
    }
}

#[test]
fn path_formatting_preserves_bytes_and_commit_boundaries() {
    let ir = r#"target triple = "x86_64-pc-linux-gnu"
@path = private constant [3 x i8] c"\FFa\00"
@num = private constant [4 x i8] c"%lu\00"
@post = private constant [4 x i8] c"%s/\00"
@append = private constant [7 x i8] c"%s/%lu\00"
@prefix = private constant [7 x i8] c"/%lu%s\00"
@refs = private constant [2 x [1 x ptr]] [[1 x ptr] [ptr @path], [1 x ptr] [ptr null]]
declare i32 @sprintf(ptr, ptr, ...)
declare ptr @strcat(ptr, ptr)
define i32 @num_only(ptr %out) {
  %n = call i32 (ptr, ptr, ...) @sprintf(ptr %out, ptr @num, i64 -1)
  ret i32 %n
}
define i32 @slash(ptr %out) {
  %n = call i32 (ptr, ptr, ...) @sprintf(ptr %out, ptr @post, ptr @path)
  ret i32 %n
}
define i32 @append_path(ptr %out) {
  %src = load ptr, ptr @refs
  %n = call i32 (ptr, ptr, ...) @sprintf(ptr %out, ptr @append, ptr %src, i64 0)
  ret i32 %n
}
define i32 @prefix_path(ptr %out) {
  %n = call i32 (ptr, ptr, ...) @sprintf(ptr %out, ptr @prefix, i64 502, ptr @path)
  ret i32 %n
}
define i1 @cat(ptr %out) {
  %p = call ptr @strcat(ptr %out, ptr @path)
  %same = icmp eq ptr %p, %out
  ret i1 %same
}
"#;
    let mut m = parser::parse(ir).unwrap();
    for _ in 0..2 {
        for (name, text) in [
            ("num_only", b"18446744073709551615".as_slice()),
            ("slash", b"\xffa/"),
            ("append_path", b"\xffa/0"),
            ("prefix_path", b"/502\xffa"),
        ] {
            let mut buf = vec![0xdd; text.len() + 2];
            assert!(
                interpreter::run_with_buffer(&m, name, &mut buf[..text.len()], &[], 1000).is_err()
            );
            assert_eq!(buf, vec![0xdd; text.len() + 2]);
            assert_eq!(
                interpreter::run_with_buffer(&m, name, &mut buf, &[], 1000),
                Ok(text.len() as u64)
            );
            assert_eq!(&buf[..text.len()], text);
            assert_eq!(&buf[text.len()..], &[0, 0xdd]);
        }
        let mut buf = *b"abc\0xxx";
        assert!(interpreter::run_with_buffer(&m, "cat", &mut buf[..5], &[], 1000).is_err());
        assert_eq!(&buf, b"abc\0xxx");
        assert_eq!(
            interpreter::run_with_buffer(&m, "cat", &mut buf, &[], 1000),
            Ok(1)
        );
        assert_eq!(&buf, b"abc\xffa\0x");
        codegen::generate(&m).unwrap();
        opt::fold(&mut m);
    }
    for bad in [
        ir.replace("i64 502", "i32 502"),
        ir.replace("ptr %src, i64 0", "i64 0, ptr %src"),
        ir.replace("%lu%s", "%lu%n"),
        ir.replace("[1 x ptr] [ptr null]", "[1 x i64] [i64 0]"),
    ] {
        assert!(parser::parse(&bad).is_err());
    }
}
