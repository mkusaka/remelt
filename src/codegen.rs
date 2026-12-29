//! Rust source lowering. Only numeric IDs and escaped literals cross into Rust syntax.
use crate::{Inst, Module, Val};
#[path = "dag.rs"]
mod dag;
use std::fmt::Write;

const SOURCE_LIMIT: usize = 32 * 1024 * 1024;

fn expr(v: Val) -> String {
    match v {
        Val::Poison => unreachable!("frontend must lower poison"),
        Val::Imm(n) => format!("{n}u64"),
        Val::Reg(i) => format!("r[{i}]"),
    }
}

const PRELUDE: &str = r#"
struct Frame {
    pc: (usize, usize, usize),
    prev: usize,
    regs: Vec<u64>,
    mark: usize,
    destination: Option<usize>,
}

impl Frame {
    fn new(id: usize, count: usize, mark: usize) -> Self {
        Self {
            pc: (id, 0, 0),
            prev: usize::MAX,
            regs: vec![0; count],
            mark,
            destination: None,
        }
    }
}

pub fn run(name: &str, args: &[u64], fuel: u64) -> Result<u64, String> {
    let mut remaining=fuel;
    if let Some(value)=direct(name,args,&mut remaining){return value.map_err(String::from)}
    execute(name, args, &mut Machine::new(fuel)).map_err(String::from)
}

pub fn run_with_buffer(name:&str,bytes:&mut [u8],args:&[u64],fuel:u64)->Result<u64,String>{
    with_buffer(bytes,args,fuel,|m,all|execute(name,all,m)).map_err(String::from)
}

fn execute(name: &str, args: &[u64], m: &mut Machine) -> Trap<u64> {
    install(m)?;
    let mut callers = Vec::<Frame>::new();
    let mut phis = Vec::<(usize,u64)>::new();
    let mut fr = match name {
"#;

const LOOP: &str = r#"
        _ => return Err("unknown function"),
    };
    loop {
        let r = &mut fr.regs;
        match fr.pc {
"#;

const END: &str = r#"
            _ => return Err("invalid block"),
        }
    }
}
"#;

/// Generate a self-contained Rust library from a validated module.
pub fn generate(module: &Module) -> Result<String, String> {
    let mut s = String::from(
        "#![forbid(unsafe_code)]\n#![allow(dead_code, unused_mut, unused_variables, unused_assignments)]\n",
    );
    s.push_str(
        include_str!("runtime.rs")
            .split("#[cfg(test)]")
            .next()
            .expect("runtime prefix"),
    );
    if module.globals.is_empty()
        && !module.functions.is_empty()
        && module.functions.len() <= 128
        && module.functions.iter().all(|f| {
            f.regs <= 128
                && f.regs >= f.args.len()
                && f.blocks.len() == 1
                && matches!(f.blocks[0].last(), Some(Inst::Ret(_)))
                && f.blocks[0].iter().all(|inst| {
                    matches!(
                        inst,
                        Inst::Nop
                            | Inst::Fma(..)
                            | Inst::Unary(..)
                            | Inst::Bin(..)
                            | Inst::Cmp(..)
                            | Inst::Cast(..)
                            | Inst::Select(..)
                            | Inst::Ret(..)
                    )
                })
        })
    {
        return scalar_module(s, module);
    }
    s.push_str(include_str!("buffer.rs"));
    s.push_str("fn install(m: &mut Machine) -> Trap<()> {\n");
    for bytes in &module.globals {
        // Escape every byte, including source paths, quotes and control bytes.
        s.push_str("m.install_global(b\"");
        for byte in bytes {
            write!(s, "\\x{byte:02x}").unwrap();
        }
        s.push_str("\")?;\n");
        if s.len() > SOURCE_LIMIT {
            return Err("generated source size limit".into());
        }
    }
    s.push_str("Ok(())}\n");
    if !module.globals.is_empty() {
        s.push_str("fn direct(_: &str,_: &[u64],_: &mut u64) -> Option<Trap<u64>> {None}\n");
    } else if dag::emit(&mut s, module)? {
        s.push_str(
            r#"
pub fn run(name:&str,args:&[u64],mut fuel:u64)->Result<u64,String>{
    direct(name,args,&mut fuel).unwrap_or(Err("unknown function")).map_err(String::from)
}

pub fn run_with_buffer(name:&str,bytes:&mut [u8],args:&[u64],fuel:u64)->Result<u64,String>{
    with_buffer(bytes,args,fuel,|m,all|direct(name,all,&mut m.fuel)
        .unwrap_or(Err("unknown function"))).map_err(String::from)
}
"#,
        );
        if s.len() > SOURCE_LIMIT {
            return Err("generated source size limit".into());
        }
        return Ok(s);
    }
    s.push_str(PRELUDE);
    for (id, f) in module.functions.iter().enumerate() {
        if f.regs > 65536 || f.regs < f.args.len() {
            return Err("invalid register count".into());
        }
        writeln!(s, "{:?} => {{", f.name).unwrap();
        writeln!(
            s,
            "if args.len() != {} {{ return Err(\"argument count\"); }}",
            f.args.len()
        )
        .unwrap();
        writeln!(s, "let mut entry = Frame::new({id}, {}, m.mark());", f.regs).unwrap();
        for (i, w) in f.args.iter().enumerate() {
            writeln!(s, "entry.regs[{i}] = args[{i}] & mask({w});").unwrap();
        }
        s.push_str("entry\n},\n");
    }
    s.push_str(LOOP);
    for (id, f) in module.functions.iter().enumerate() {
        for (block, insts) in f.blocks.iter().enumerate() {
            writeln!(s, "({id},{block},0) => {{\nm.charge({})?;", insts.len()).unwrap();
            // Read every incoming edge from the old register state before committing any value.
            let phis = insts
                .iter()
                .take_while(|i| matches!(i, Inst::Phi(..)))
                .count();
            if phis != 0 {
                for inst in &insts[..phis] {
                    if let Inst::Phi(dst, edges) = inst {
                        writeln!(s, "phis.push(({dst}usize, match fr.prev {{").unwrap();
                        for &(from, value) in edges {
                            writeln!(s, "{from} => {},", expr(value)).unwrap();
                        }
                        s.push_str("_ => return Err(\"phi edge\"),}));\n");
                    }
                }
                s.push_str("for (dst, val) in phis.drain(..) { r[dst] = val; }\n");
            }
            for (pos, inst) in insts.iter().enumerate().skip(phis) {
                use Inst::*;
                match *inst {
                    Nop | Fma(..) | Unary(..) | Bin(..) | Cmp(..) | Cast(..) | Select(..) => {
                        scalar(&mut s, inst)
                    }
                    Copy(d, a, n, mv) => {
                        writeln!(s, "m.copy({}, {}, {}, {mv})?;", expr(d), expr(a), expr(n))
                    }
                    Fill(d, v, n) => writeln!(s, "m.fill({}, {}, {})?;", expr(d), expr(v), expr(n)),
                    Unreachable => writeln!(s, r#"return Err("reached unreachable");"#),
                    Freeze(d, v) => writeln!(s, "r[{d}]={};", expr(v)),
                    Guard(v) => {
                        writeln!(s, r#"if {}!=0{{return Err("poison consumed")}}"#, expr(v))
                    }
                    Malloc(d,n)=>writeln!(s,"r[{d}] = m.heap_alloc({},false)?;",expr(n)),
                    Calloc(d,n,size)=>writeln!(s,r#"r[{d}] = m.heap_alloc({}.checked_mul({}).ok_or("allocation overflow")?,true)?;"#,expr(n),expr(size)),
                    Realloc(d,p,n)=>writeln!(s,"r[{d}] = m.heap_resize({},{})?;",expr(p),expr(n)),
                    Free(p)=>writeln!(s,"m.heap_free({})?;",expr(p)),
                    Alloca(d, n) => writeln!(s, "r[{d}] = m.alloc({n})?;"),
                    Load(d, w, p) => writeln!(s, "r[{d}] = m.load({}, {w})?;", expr(p)),
                    Store(w, v, p) => writeln!(s, "m.store({}, {w}, {})?;", expr(p), expr(v)),
                    Gep(d, p, stride, w, i) => {
                        writeln!(s, "r[{d}] = gep({}, {stride}, {w}, {})?;", expr(p), expr(i))
                    }
                    Br(to) => writeln!(s, "fr.prev = {block}; fr.pc = ({id},{to},0);"),
                    Cond(c, a, b) => writeln!(
                        s,
                        "fr.prev = {block}; fr.pc = ({id},if {} != 0 {{ {a} }} else {{ {b} }},0);",
                        expr(c)
                    ),
                    Phi(..) => return Err("late phi".into()),
                    Call(dest, target, ref args) => {
                        let callee = module.functions.get(target).ok_or("invalid callee")?;
                        if args.len() != callee.args.len() {
                            return Err("arity mismatch".into());
                        }
                        let resume = pos + 1;
                        s.push_str("if callers.len() >= 63 { return Err(\"call depth\"); }\n");
                        writeln!(
                            s,
                            "let mut child = Frame::new({target}, {}, m.mark());",
                            callee.regs
                        )
                        .unwrap();
                        for (i, (&a, w)) in args.iter().zip(&callee.args).enumerate() {
                            writeln!(s, "child.regs[{i}] = {} & mask({w});", expr(a)).unwrap();
                        }
                        writeln!(s, "fr.destination = {dest:?}; fr.pc.2 = {resume};").unwrap();
                        writeln!(
                            s,
                            "callers.push(fr); fr = child;\n}},\n({id},{block},{resume}) => {{"
                        )
                    }
                    Ret(val) => {
                        let result = expr(val.unwrap_or(Val::Imm(0)));
                        writeln!(s, "let result = {result} & mask({});", f.ret).unwrap();
                        s.push_str("m.restore(fr.mark);\n");
                        s.push_str("let Some(parent) = callers.pop() else {return Ok(result);};\n");
                        writeln!(
                            s,
                            "fr = parent; if let Some(d) = fr.destination {{fr.regs[d] = result;}}"
                        )
                    }
                }
                .unwrap();
                if s.len() > SOURCE_LIMIT {
                    return Err("generated source size limit".into());
                }
            }
            s.push_str("},\n");
        }
    }
    s.push_str(END);
    if s.len() > SOURCE_LIMIT {
        return Err("generated source size limit".into());
    }
    Ok(s)
}

fn scalar(s: &mut String, inst: &Inst) -> std::fmt::Result {
    use Inst::*;
    match *inst {
        Nop => Ok(()),
        Fma(d, w, a, b, c) => {
            writeln!(s, "r[{d}] = fma({w},{},{},{})?;", expr(a), expr(b), expr(c))
        }
        Unary(d, ref op, w, a) => writeln!(s, "r[{d}] = unary({op:?}, {w}, {})?;", expr(a)),
        Bin(d, ref op, w, a, b) if matches!(op.as_str(), "add" | "sub" | "mul") => {
            writeln!(
                s,
                "r[{d}] = {}.wrapping_{op}({}) & mask({w});",
                expr(a),
                expr(b)
            )
        }
        Bin(d, ref op, w, a, b) if matches!(op.as_str(), "and" | "or" | "xor") => {
            let symbol = match op.as_str() {
                "and" => "&",
                "or" => "|",
                _ => "^",
            };
            writeln!(
                s,
                "r[{d}] = ({} {symbol} {}) & mask({w});",
                expr(a),
                expr(b)
            )
        }
        Cmp(d, ref op, w, a, b) => {
            let symbol = match op.as_str() {
                "eq" => "==",
                "ne" => "!=",
                "ugt" | "sgt" => ">",
                "uge" | "sge" => ">=",
                "ult" | "slt" => "<",
                "ule" | "sle" => "<=",
                _ => return writeln!(s, "r[{d}]=cmp({op:?},{w},{},{})?;", expr(a), expr(b)),
            };
            let value = |v| {
                if op.starts_with('s') {
                    format!("signed({}, {w})", expr(v))
                } else {
                    format!("({} & mask({w}))", expr(v))
                }
            };
            writeln!(s, "r[{d}] = u64::from({} {symbol} {});", value(a), value(b))
        }
        Bin(d, ref op, w, a, Val::Imm(b))
            if matches!(op.as_str(), "sdiv" | "srem") && crate::runtime::signed(b, w) > 0 =>
        {
            let symbol = if op == "sdiv" { "/" } else { "%" };
            let denominator = crate::runtime::signed(b, w);
            writeln!(
                s,
                "r[{d}] = ((signed({}, {w}) {symbol} {denominator}i64) as u64) & mask({w});",
                expr(a)
            )
        }
        Bin(d, ref op, w, a, Val::Imm(b))
            if matches!(op.as_str(), "ashr" | "lshr" | "shl") && b < u64::from(w.min(64)) =>
        {
            match op.as_str() {
                "ashr" => writeln!(
                    s,
                    "r[{d}] = ((signed({}, {w}) >> {b}) as u64) & mask({w});",
                    expr(a)
                ),
                "lshr" => writeln!(s, "r[{d}] = ({} & mask({w})) >> {b};", expr(a)),
                _ => writeln!(s, "r[{d}] = ({} << {b}) & mask({w});", expr(a)),
            }
        }
        Cast(d, ref op, w, a, out) if op == "sext" => writeln!(
            s,
            "r[{d}] = (signed({}, {w}) as u64) & mask({out});",
            expr(a)
        ),
        Cast(d, ref op, w, a, out) if op == "zext" || op == "trunc" => {
            writeln!(s, "r[{d}] = {} & mask({});", expr(a), w.min(out))
        }
        Bin(d, ref op, w, a, b) => {
            writeln!(s, "r[{d}] = bin({op:?}, {w}, {}, {})?;", expr(a), expr(b))
        }
        Cast(d, ref op, w, a, out) => {
            writeln!(s, "r[{d}] = cast({op:?}, {w}, {}, {out})?;", expr(a))
        }
        Select(d, c, a, b) => writeln!(
            s,
            "r[{d}] = if {} != 0 {{ {} }} else {{ {} }};",
            expr(c),
            expr(a),
            expr(b)
        ),

        _ => unreachable!("only scalar operations"),
    }
}

// Small straight-line modules need no heap frame, call stack or block dispatch.
fn scalar_module(mut s: String, module: &Module) -> Result<String, String> {
    s.push_str(
        r#"
pub fn run(name:&str,args:&[u64],fuel:u64) -> Result<u64,String> {
    match name {
"#,
    );
    for f in &module.functions {
        writeln!(s, "{:?} => {{", f.name).unwrap();
        writeln!(
            s,
            "if args.len() != {} {{ return Err(\"argument count\".into()); }}",
            f.args.len()
        )
        .unwrap();
        writeln!(
            s,
            "if fuel < {} {{ return Err(\"out of fuel\".into()); }}",
            f.blocks[0].len()
        )
        .unwrap();
        writeln!(s, "let mut r = [0u64; {}];", f.regs).unwrap();
        for (i, w) in f.args.iter().enumerate() {
            writeln!(s, "r[{i}] = args[{i}] & mask({w});").unwrap();
        }
        for inst in &f.blocks[0] {
            match inst {
                Inst::Ret(v) => writeln!(
                    s,
                    "return Ok({} & mask({}));",
                    expr(v.unwrap_or(Val::Imm(0))),
                    f.ret
                ),
                _ => scalar(&mut s, inst),
            }
            .unwrap();
            if s.len() > SOURCE_LIMIT {
                return Err("generated source size limit".into());
            }
        }
        s.push_str("},\n");
    }
    s.push_str("_=>Err(\"unknown function\".into()),\n}\n}\n");
    Ok(s)
}
