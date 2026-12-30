#![forbid(unsafe_code)]
#[path = "support/programs.rs"]
mod programs;
use remelt::{codegen::generate, interpreter::run, opt, parser::parse};
use std::{env, fmt::Write, fs};

#[test]
fn promotion_budget_is_inclusive_and_rejection_is_atomic() {
    for extra in [false, true] {
        let mut ir = String::from("define i8 @f() {\n");
        for i in 0..256 {
            writeln!(ir, "%p{i} = alloca [4096 x i8]").unwrap();
        }
        if extra {
            ir.push_str("%extra = alloca i8\n");
        }
        ir.push_str("%q = getelementptr i8, ptr %p255, i64 4095\nstore i8 73, ptr %q\n%v = load i8, ptr %q\nret i8 %v\n}");
        let original = parse(&ir).unwrap();
        let mut optimized = original.clone();
        assert_eq!(opt::promote(&mut optimized), if extra { 0 } else { 259 });
        if extra {
            assert_eq!(generate(&original).unwrap(), generate(&optimized).unwrap());
        }
        for fuel in [259, 260, 261] {
            assert_eq!(
                run(&original, "f", &[], fuel),
                run(&optimized, "f", &[], fuel)
            );
        }
    }
}

#[test]
fn loads_must_match_both_the_start_and_bit_width_of_a_store() {
    for (offset, width, expected) in [(0, 16, 0x1234), (0, 8, 0x34), (1, 8, 0x12)] {
        let ir = format!(
            "define i{width} @f() {{
 %p = alloca i16
 store i16 4660, ptr %p
 %q = getelementptr i8, ptr %p, i64 {offset}
 %v = load i{width}, ptr %q
 ret i{width} %v
}}"
        );
        let mut module = parse(&ir).unwrap();
        assert_eq!(opt::promote(&mut module), if width == 16 { 4 } else { 0 });
        assert_eq!(run(&module, "f", &[], 5), Ok(expected));
    }
}

fn kernel(n: usize, update: &str, condition: &str) -> String {
    let mut ir = String::from(
        "define i8 @f(i8 %x) {
entry:
 br label %body
body:
 %i = phi i8 [ 0, %entry ], [ %next, %body ]
",
    );
    for j in 0..n {
        writeln!(ir, "%v{j} = add i8 %i, 1").unwrap();
    }
    if condition == "%other" {
        ir.push_str(" %other = icmp ne i8 %i, 0\n");
    }
    writeln!(
        ir,
        " %next = {update}
 %again = icmp ne i8 %next, 4
 br i1 {condition}, label %body, label %exit
exit:
 ret i8 %next
}}"
    )
    .unwrap();
    ir
}

#[test]
fn counted_loop_requires_its_own_counter_comparison_and_bounded_body() {
    for (n, update, condition, eligible) in [
        (60, "add i8 %i, 1", "%again", true),
        (61, "add i8 %i, 1", "%again", false),
        (0, "add i8 %x, 1", "%again", false),
        (0, "xor i8 %i, 1", "%again", false),
        (0, "add i8 %i, 1", "%other", false),
    ] {
        let ir = kernel(n, update, condition);
        let module = parse(&ir).unwrap();
        let code = generate(&module).unwrap();
        assert_eq!(code.contains("let backedges="), eligible, "{ir}");
        assert_eq!(code.contains("continue;"), !eligible);
    }
}

#[test]
fn dag_stops_after_sixty_four_blocks() {
    for blocks in [64, 65] {
        let mut ir = String::from("define i8 @f() {\n");
        for i in 1..blocks {
            writeln!(ir, " br label %b{i}\nb{i}:").unwrap();
        }
        ir.push_str(" ret i8 99\n}");
        let module = parse(&ir).unwrap();
        assert_eq!(
            generate(&module).unwrap().contains("fn dag0("),
            blocks == 64
        );
        assert_eq!(run(&module, "f", &[], blocks), Ok(99));
        assert_eq!(
            run(&module, "f", &[], blocks - 1),
            Err("out of fuel".into())
        );
    }
}

#[test]
fn scalar_dispatch_stops_after_128_functions() {
    let mut ir = String::new();
    for i in 0..129 {
        writeln!(ir, "define i8 @f{i}() {{\n ret i8 {i}\n}}").unwrap();
        if i >= 127 {
            let module = parse(&ir).unwrap();
            assert_eq!(
                generate(&module).unwrap().contains("pub fn entry_127("),
                i == 127
            );
            assert_eq!(run(&module, "f127", &[], 1), Ok(127));
        }
    }
}

#[test]
fn wide_parallel_copies_keep_the_last_phi_and_fuel_boundary() {
    // Force frame dispatch so the DAG path cannot bypass the PHI copy.
    let mut ir = String::new();
    for count in [16, 17] {
        writeln!(
            ir,
            "define i8 @f{count}(i1 %choose) {{
entry:
 %slot = alloca [9 x i8]
 br i1 %choose, label %left, label %right
left:
 br label %join
right:
 br label %join
join:"
        )
        .unwrap();
        for j in 1..=count {
            writeln!(ir, "%p{j} = phi i8 [ {j}, %left ], [ {}, %right ]", 100 + j).unwrap();
        }
        writeln!(ir, "ret i8 %p{count}\n}}").unwrap();
    }
    let module = parse(&ir).unwrap();
    let mut code = generate(&module).unwrap();
    assert_eq!(code.matches(")=match fr.prev {").count(), 1);
    assert_eq!(code.matches("phis.push((").count(), 17);
    code.push_str("fn main(){\n");
    for count in [16, 17] {
        for flag in [0, 1] {
            let name = format!("f{count}");
            let fuel = count + 4;
            let expected = if flag == 0 { 100 + count } else { count };
            assert_eq!(run(&module, &name, &[flag], fuel), Ok(expected));
            writeln!(
                code,
                "assert_eq!(run({name:?},&[{flag}],{fuel}),Ok({expected}));
assert_eq!(run({name:?},&[{flag}],{fuel}-1),Err(\"out of fuel\".into()));"
            )
            .unwrap();
        }
    }
    code.push('}');
    let dir = env::temp_dir().join(format!("remelt-phi-limit-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    programs::Programs::new(&dir, false).run(code);
    fs::remove_dir_all(dir).unwrap();
}
