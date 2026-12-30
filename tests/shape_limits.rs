#![forbid(unsafe_code)]

use remelt::{Function, Inst, Module, Val, codegen::pair_span_entry, interpreter, parser::parse};
use std::fmt::Write;

const TARGET: &str = "target triple = \"x86_64-pc-linux-gnu\"\n";

fn reject(ir: &str, reason: &str) {
    let error = parse(ir).unwrap_err();
    assert!(error.contains(reason), "expected {reason}, got {error}");
}

fn probe(expression: &str) -> String {
    format!("define i32 @probe() {{\n  %v = {expression}\n  ret i32 1\n}}\n")
}

#[test]
fn lane_counts_constants_and_storage_have_distinct_limits() {
    for n in [1, 16] {
        let ir = probe(&format!("add <{n} x i8> zeroinitializer, splat (i8 1)"));
        parse(&ir).unwrap();
    }
    for shape in ["0 x i8", "17 x i8", "2 x i7"] {
        reject(
            &probe(&format!("add <{shape}> zeroinitializer, zeroinitializer")),
            "unsupported vector shape",
        );
    }
    for (expr, reason) in [
        (
            "add <2 x i8> <i8 1, i16 2>, zeroinitializer",
            "vector lane type mismatch",
        ),
        (
            "add <2 x i8> splat (i16 1), zeroinitializer",
            "vector splat type mismatch",
        ),
        (
            "insertelement <2 x i8> zeroinitializer, i16 1, i32 0",
            "inserted lane type mismatch",
        ),
        (
            "select <2 x i1> zeroinitializer, <3 x i8> zeroinitializer, <3 x i8> zeroinitializer",
            "mask length mismatch",
        ),
        (
            "select i1 true, <2 x i8> zeroinitializer, <2 x i16> zeroinitializer",
            "vector select types differ",
        ),
        (
            "shufflevector <2 x i8> zeroinitializer, <2 x i16> zeroinitializer, <1 x i32> zeroinitializer",
            "shuffle operand shape mismatch",
        ),
        (
            "shufflevector <2 x i8> zeroinitializer, <2 x i8> zeroinitializer, <1 x i16> zeroinitializer",
            "expected i32 shuffle mask",
        ),
        (
            "shufflevector <2 x i8> zeroinitializer, <2 x i8> zeroinitializer, <1 x float> zeroinitializer",
            "expected i32 shuffle mask",
        ),
    ] {
        reject(&probe(expr), reason);
    }
    reject(
        &probe("fneg <2 x i8> zeroinitializer"),
        "unsupported vector operation",
    );
    parse(&probe("alloca <8 x i1>")).unwrap();
    for ty in ["<4 x i1>", "<3 x i8>"] {
        reject(
            &probe(&format!("alloca {ty}")),
            "unsupported vector storage layout",
        );
    }
    let custom = format!(
        "target datalayout = \"e-v64:128\"\n{}",
        probe("alloca <2 x i32>")
    );
    reject(&custom, "unsupported vector storage layout");
}

#[test]
fn vector_intrinsic_arguments_match_the_declared_shape() {
    for (expr, reason) in [
        (
            "call <2 x float> @llvm.fabs.v4f32(<2 x float> zeroinitializer)",
            "invalid floating vector intrinsic signature",
        ),
        (
            "call <2 x float> @llvm.fabs.v2f32(<2 x double> zeroinitializer)",
            "floating vector argument type mismatch",
        ),
        (
            "call <2 x i8> @llvm.bswap.v2i8(<2 x i8> zeroinitializer)",
            "invalid vector byte swap width",
        ),
        (
            "call <2 x i8> @llvm.unknown.v2i8(<2 x i8> zeroinitializer)",
            "unsupported vector intrinsic",
        ),
        (
            "call <2 x i8> @llvm.ctpop.v2i8(<2 x i16> zeroinitializer)",
            "vector",
        ),
        (
            "call <2 x i8> @llvm.umin.v2i8(<2 x i8> zeroinitializer, <1 x i8> zeroinitializer)",
            "vector argument type mismatch",
        ),
        (
            "call i32 @llvm.vector.reduce.add.v2f32(<2 x float> zeroinitializer)",
            "vector reduction type mismatch",
        ),
    ] {
        reject(&probe(expr), reason);
    }
    for (ty, name, reason) in [
        (
            "float",
            "fabs.v2f32",
            "invalid floating vector intrinsic signature",
        ),
        ("i8", "ctpop.v2i8", "vector intrinsic"),
    ] {
        let call = probe(&format!(
            "call <2 x {ty}> @llvm.{name}(<2 x {ty}> zeroinitializer)"
        ));
        let clash = format!("define i32 @llvm.{name}() {{\nret i32 1\n}}\n{call}");
        reject(&clash, reason);
    }
}

#[test]
fn call_attributes_do_not_consume_a_following_instruction() {
    let ir = r#"
define i32 @count() {
  %a = call <2 x float> @llvm.fabs.v2f32(<2 x float> zeroinitializer) #0
  %b = call <2 x i32> @llvm.ctpop.v2i32(<2 x i32> <i32 7, i32 3>) #0
  %c = call <2 x i32> @llvm.umin.v2i32(<2 x i32> %b, <2 x i32> splat (i32 2)) #0
  %d = call i32 @llvm.vector.reduce.add.v2i32(<2 x i32> %c) #0
  ret i32 %d
}
attributes #0 = { nounwind }
"#;
    assert_eq!(
        interpreter::run(&parse(ir).unwrap(), "count", &[], 128),
        Ok(4)
    );
}

#[test]
fn mixed_scalar_and_vector_phis_check_backedge_shapes() {
    let ir = r#"
define i8 @mixed() {
entry:
  br label %loop
loop:
  %i = phi i8 [ 0, %entry ], [ %j, %loop ]
  %v = phi <2 x i8> [ zeroinitializer, %entry ], [ %next, %loop ]
  %next = add <2 x i8> %v, splat (i8 3)
  %j = add i8 %i, 1
  %more = icmp ult i8 %j, 3
  br i1 %more, label %loop, label %done
done:
  %lane = extractelement <2 x i8> %v, i32 1
  ret i8 %lane
}
"#;
    assert_eq!(
        interpreter::run(&parse(ir).unwrap(), "mixed", &[], 128),
        Ok(6)
    );
    let changed = ir.replace("add <2 x i8> %v", "add <4 x i8> zeroinitializer");
    reject(&changed, "vector phi shape mismatch");
}

const PAIR: &str = "define { i8, i32 } @pair() {\nret { i8, i32 } { i8 3, i32 17 }\n}\n";

#[test]
fn pair_return_type_and_target_layout_must_match() {
    for fields in ["i8", "i8, i16, i32"] {
        let load = probe(&format!("load {{ {fields} }}, ptr null"));
        reject(&format!("{TARGET}{load}"), "expected a two-field result");
    }
    reject(PAIR, "unsupported numeric pair layout");
    let ir = format!("{TARGET}{PAIR}");
    parse(&format!("target datalayout = \"e-p:64:64\"\n{ir}")).unwrap();
    let parsed = parse(&ir).unwrap();
    assert_eq!(pair_span_entry(&parsed, 0).unwrap().0, 8);
    reject(
        &ir.replace("ret { i8, i32 } { i8", "ret { i16, i32 } { i16"),
        "pair result type mismatch",
    );
    reject(&ir.replace("i8", "i7"), "unsupported numeric pair layout");
    reject(
        &format!("target datalayout = \"e-i32:16\"\n{ir}"),
        "unsupported numeric pair layout",
    );
    let wide = ir.replace("i32", "i64");
    reject(
        &format!("target datalayout = \"e-p:64:64\"\n{wide}"),
        "unsupported numeric pair layout",
    );
    let layout = format!("target datalayout = \"e-i64:64\"\n{wide}");
    assert_eq!(pair_span_entry(&parse(&layout).unwrap(), 0).unwrap().0, 16);
}

#[test]
fn pair_call_target_and_argument_limits_include_the_result_pointer() {
    let read = "define i32 @read(ptr %fp) {\n%p = call { i8, i32 } %fp()\n%v = extractvalue { i8, i32 } %p, 1\nret i32 %v\n}\n";
    let direct_zero = read.replace("%fp()", "@pair() #0");
    let zero = parse(&format!("{TARGET}{PAIR}{direct_zero}")).unwrap();
    assert_eq!(interpreter::run(&zero, "read", &[0], 128), Ok(17));
    let mut ir = format!("{TARGET}{read}");
    reject(&ir, "no matching pair target");
    for i in 0..64 {
        ir.push_str(&PAIR.replace("@pair", &format!("@p{i}")));
    }
    parse(&ir).unwrap();
    ir.push_str(PAIR);
    reject(&ir, "too many matching pair targets");

    let mut formal = String::new();
    for i in 0..255 {
        if i != 0 {
            formal.push_str(", ");
        }
        write!(&mut formal, "i8 %a{i}").unwrap();
    }
    let target = PAIR.replace("pair()", &format!("pair({formal})"));
    let args = ["i8 1"; 255].join(", ");
    let direct = read.replace("%fp()", &format!("@pair({args})"));
    let module = parse(&format!("{TARGET}{target}{direct}")).unwrap();
    assert_eq!(interpreter::run(&module, "read", &[0], 1024), Ok(17));
    let extra = direct.replace("@pair(", "@pair(i8 1, ");
    reject(
        &format!("{TARGET}{target}{extra}"),
        "too many pair arguments",
    );
    let mismatch = read.replace("%fp()", "@pair(ptr null)");
    reject(
        &format!("{TARGET}{PAIR}{mismatch}"),
        "pair call type mismatch",
    );
}

#[test]
fn pair_stores_respect_the_second_field_offset() {
    let ir = r#"
define i32 @store_pair() {
  %p = alloca [8 x i8], align 4
  store { i8, i32 } { i8 42, i32 257 }, ptr %p, align 4
  %q = getelementptr i8, ptr %p, i64 4
  %v = load i32, ptr %q, align 4
  ret i32 %v
}
"#;
    let module = parse(&format!("{TARGET}{ir}")).unwrap();
    assert_eq!(interpreter::run(&module, "store_pair", &[], 128), Ok(257));
}

#[test]
fn exact_pair_span_guards_reject_noncanonical_lowerings() {
    // Exercise the public specialization independently of parser admission.
    let mut module = parse(&format!("{TARGET}{PAIR}")).unwrap();
    let f = &mut module.functions[0];
    f.regs = 64;
    while f.blocks[0].len() < 64 {
        f.blocks[0].insert(0, Inst::Nop);
    }
    assert_eq!(pair_span_entry(&module, 0).unwrap().0, 8);
    assert!(pair_span_entry(&module, 1).is_none());
    let reject_shape = |change: fn(&mut Function)| {
        let mut changed: Module = module.clone();
        change(&mut changed.functions[0]);
        assert!(pair_span_entry(&changed, 0).is_none());
    };
    reject_shape(|f| f.regs = 65);
    reject_shape(|f| f.args[0] = 32);
    reject_shape(|f| f.variadic = true);
    reject_shape(|f| f.ret = 8);
    reject_shape(|f| f.blocks[0].insert(0, Inst::Nop));
    reject_shape(|f| f.blocks.push(vec![Inst::Ret(None)]));
    reject_shape(|f| f.blocks[0][0] = Inst::Alloca(4, 1));
    reject_shape(|f| f.blocks[0][63] = Inst::Ret(Some(Val::Imm(0))));
    reject_shape(|f| f.blocks[0][61] = Inst::Store(7, Val::Imm(1), Val::Reg(0)));
    reject_shape(|f| {
        let Inst::Store(w, _, _) = &mut f.blocks[0][62] else {
            panic!()
        };
        *w = 24;
    });
    reject_shape(|f| {
        let Inst::Store(_, _, p) = &mut f.blocks[0][62] else {
            panic!()
        };
        *p = Val::Reg(0);
    });
    reject_shape(|f| {
        let Inst::Gep(_, _, _, _, p) = &mut f.blocks[0][60] else {
            panic!()
        };
        *p = Val::Imm(1);
    });
}
