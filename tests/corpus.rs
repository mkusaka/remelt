#![forbid(unsafe_code)]
use remelt::{codegen, interpreter, opt, parser};

fn next(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
    *seed
}

#[test]
fn deterministic_grammar_properties() {
    let mut seed = 481;
    for _ in 0..2048 {
        let w = 1 + next(&mut seed) % 64;
        let mask = u64::MAX >> (64 - w);
        let a = next(&mut seed) & mask;
        let b = next(&mut seed) & mask;
        let input = format!(
            "define i{w} @f(i{w} %n) {{\n %x = add i{w} {a}, {b}\n %y = xor i{w} %n, %x\n ret i{w} %y\n}}"
        );
        let mut m = parser::parse(&input).unwrap();
        let n = next(&mut seed);
        let expected = ((a.wrapping_add(b)) ^ n) & mask;
        assert_eq!(interpreter::run(&m, "f", &[n], 3), Ok(expected));
        opt::fold(&mut m);
        assert_eq!(interpreter::run(&m, "f", &[n], 3), Ok(expected));
        assert_eq!(opt::fold(&mut m), 0);
    }
}

#[test]
fn perturb_seed_corpus() {
    let mut seed = 473;
    let mut paths = std::fs::read_dir("fuzz/seeds")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "ll"))
        .collect::<Vec<_>>();
    assert!(!paths.is_empty());
    paths.sort();
    paths.insert(0, "examples/triangular.ll".into());
    for path in paths {
        let source = std::fs::read_to_string(&path).unwrap();
        let count = if path.ends_with("triangular.ll") || path.ends_with("memory.ll") {
            4096
        } else {
            512
        };
        for _ in 0..count {
            let mut bytes = source.as_bytes().to_vec();
            let index = next(&mut seed) as usize % bytes.len();
            match next(&mut seed) % 3 {
                0 => {
                    bytes.remove(index);
                }
                1 => bytes[index] = (next(&mut seed) % 128) as u8,
                _ => bytes.insert(index, (next(&mut seed) % 128) as u8),
            }
            let s = String::from_utf8(bytes).unwrap();
            if let Ok(mut m) = parser::parse(&s) {
                if next(&mut seed) & 1 == 1 {
                    opt::zero_malloc(&mut m);
                }
                let a = codegen::generate(&m);
                assert_eq!(a, codegen::generate(&m));
                let f = &m.functions[0];
                let name = f.name.clone();
                let args = vec![1; f.args.len()];
                let r = interpreter::run(&m, &name, &args, 128);
                opt::promote(&mut m);
                opt::narrow_unsigned(&mut m);
                opt::fold(&mut m);
                assert_eq!(r, interpreter::run(&m, &name, &args, 128), "{path:?}: {s}");
            }
        }
    }
}
