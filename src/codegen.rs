//! Rust source lowering. Only numeric IDs and escaped literals cross into Rust syntax.
use crate::{Inst, Module, Val};
#[path = "block_locals.rs"]
mod block_locals;
#[path = "copy_loop.rs"]
mod copy_loop;
#[path = "dag.rs"]
mod dag;
#[path = "direct_core.rs"]
mod direct_core;
pub use direct_core::generate_core;
#[path = "pair_entry.rs"]
mod pair_entry;
pub use pair_entry::pair_span_entry;
use std::fmt::Write;

const SOURCE_LIMIT: usize = 32 * 1024 * 1024;

// A leaf can visit its entry at most once. Every allocation is in that
// entry, so its live IDs form a dense interval above a possible host buffer.
fn leaf_layout(module: &Module) -> Option<(usize, usize)> {
    use Inst::*;
    if !module.globals.is_empty() || !module.writable.is_empty() {
        return None;
    }
    let mut slots = 0;
    let mut regs = 0;
    for f in &module.functions {
        if f.variadic || f.regs > 128 {
            return None;
        }
        regs = regs.max(f.regs);
        let mut count = 0;
        for (index, block) in f.blocks.iter().enumerate() {
            for op in block {
                match op {
                    Alloca(_, n) if index == 0 && *n <= 8 => count += 1,
                    Alloca(..)
                    | StackArray(..)
                    | StackSave(..)
                    | StackRestore(..)
                    | Br(0)
                    | Cond(_, 0, _)
                    | Cond(_, _, 0)
                    | Call(..)
                    | Invoke(..)
                    | Strtod(..)
                    | NumberLiteral(..)
                    | NumberIo(..)
                    | FormatPath(..)
                    | CatchValue(..)
                    | ExceptionTag(..)
                    | Landing(..)
                    | Raise(..)
                    | RaiseTo(..)
                    | Indirect(..)
                    | Malloc(..)
                    | Realloc(..)
                    | Calloc(..)
                    | Free(..)
                    | Copy(..)
                    | Fill(..) => return None,
                    _ => {}
                }
            }
        }
        slots = slots.max(count);
    }
    (1..=8).contains(&slots).then_some((slots, regs))
}

fn expr(v: Val) -> String {
    match v {
        Val::Poison => unreachable!("frontend must lower poison"),
        Val::Imm(n) => format!("{n}u64"),
        Val::Reg(i) => format!("r[{i}]"),
    }
}

// Only an explicit guest throw or resume reaches this path. A trap
// returns immediately, even when a handler is live in a parent frame.
const UNWIND: &str = r#"
loop {
    m.restore(fr.mark);
    let Some(parent) = callers.pop() else { return Err("uncaught exception"); };
    fr = parent;
    if let Some(target) = fr.handler.take() {
        fr.pc = (fr.pc.0, target, 0);
        fr.destination = None;
        break;
    }
}
"#;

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

#[inline]
pub fn run(name: &str, args: &[u64], fuel: u64) -> Result<u64, String> {
    let mut remaining=fuel;
    if let Some(value)=direct(name,args,&mut remaining){return value.map_err(String::from)}
    dispatch(name,args,fuel)
}

fn dispatch(name:&str,args:&[u64],fuel:u64)->Result<u64,String>{
    execute(name, args, &mut Machine::new(fuel)).map_err(String::from)
}

#[inline(always)]
pub fn run_with_buffer(name:&str,bytes:&mut [u8],args:&[u64],fuel:u64)->Result<u64,String>{
    run_with_buffer_at::<0>(name,bytes,args,fuel)
}

#[inline(always)]
pub fn run_with_buffer_at<const POS: usize>(name:&str,bytes:&mut [u8],args:&[u64],fuel:u64)->Result<u64,String>{
"#;

const EXECUTE: &str = r#"    with_buffer(bytes,args,fuel,|m,all|{
        if POS != 0 { position_buffer(all, POS)?; }
        execute(name,all,m)
    }).map_err(String::from)
}

fn call_region<const POINTER:bool>(name:&str, bytes:&mut [u8], args:&[RegionArg], fuel:u64)->Result<u64,String>{
"#;

const REGION_EXECUTE: &str = r#"    let size = bytes.len() as u64;
    with_buffer(bytes, &[], fuel, |m, base| {
        let value = region_words(args, base[0], size, |words| execute(name, words, m))?;
        if POINTER {region_result(value, base[0], size)} else {Ok(value)}
    }).map_err(String::from)
}

fn execute(name: &str, args: &[u64], m: &mut Machine) -> Trap<u64> {
    if m.first_entry() { install(m)?; }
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

// A complete scalar DAG cannot read or mutate a guest buffer. Preserve the
// first allocation token, budget accounting and error ordering of with_buffer
// without materializing any guest memory.
const PURE_DAG_API: &str = r#"
fn region_entry(name:&str, words:&[u64], fuel:&mut u64)->Trap<u64>{
    direct(name,words,fuel).unwrap_or(Err("unknown function"))
}
#[inline]
pub fn run(name:&str,args:&[u64],mut fuel:u64)->Result<u64,String>{
    direct(name,args,&mut fuel).unwrap_or(Err("unknown function")).map_err(String::from)
}

pub fn run_with_buffer(name:&str,bytes:&mut [u8],args:&[u64],fuel:u64)->Result<u64,String>{
    run_with_buffer_at::<0>(name,bytes,args,fuel)
}

#[inline]
pub fn run_with_buffer_at<const POS: usize>(name:&str,bytes:&mut [u8],args:&[u64],fuel:u64)->Result<u64,String>{
    if args.len() >= 65536 { return Err("argument count".into()); }
    let size = bytes.len() as u64;
    let mut remaining = fuel.checked_sub(size).ok_or("out of fuel")?;
    if bytes.len() > MEMORY_LIMIT { return Err("memory limit".into()); }
    // The register-only backend admits at most 128 argument registers.
    let value = buffer_arguments::<128>(1u64 << 32,args,|all|{
        if POS != 0 { position_buffer(all, POS)?; }
        direct(name,all,&mut remaining).unwrap_or(Err("unknown function"))
    })?;
    remaining.checked_sub(size).ok_or("out of fuel")?;
    Ok(value)
}
"#;

// Share exact definitions with the interpreter. Only register-only backends
// reach this point. They never need GEP, allocation, or the machine itself.
const PURE_INSTANCE: &str = r#"
#[derive(Default)]
pub struct Instance { closed: bool }
impl Instance {
    pub fn new()->Self { Self::default() }
    pub fn run(&mut self, name:&str,args:&[u64],fuel:u64)->Result<u64,String>{
        if self.closed { return Err("instance closed".into()) }
        self.closed = true;
        let value = run(name,args,fuel)?;
        self.closed = false;
        Ok(value)
    }
}
"#;

fn finish_pure(mut s: String, runtime: &str) -> Result<String, String> {
    s.push_str(PURE_INSTANCE);
    s.push_str(r#"
fn call_region<const POINTER:bool>(name:&str,bytes:&mut [u8],args:&[RegionArg],fuel:u64)->Result<u64,String>{
    let size = bytes.len() as u64;
    let mut remaining = fuel.checked_sub(size).ok_or("out of fuel")?;
    if bytes.len() > MEMORY_LIMIT { return Err("memory limit".into()); }
    let value = region_words(args, 1u64 << 32, size, |words| region_entry(name, words, &mut remaining))?;
    let output = if POINTER {region_result(value, 1u64 << 32, size)?} else {value};
    remaining.checked_sub(size).ok_or("out of fuel")?;
    Ok(output)
}
"#);
    let section = |start: &str| runtime.find(start).ok_or("missing runtime section");
    let machine = section("pub(crate) struct Machine")?;
    let mask = section("pub(crate) fn mask(")?;
    let gep = section("pub(crate) fn gep(")?;
    let helpers = runtime[mask..gep]
        .trim_end()
        .strip_suffix("#[inline]")
        .ok_or("missing GEP attribute")?;
    let bin = section("pub(crate) fn bin(")?;
    s.push_str(&runtime[..machine]);
    s.push_str(helpers);
    // Direct arithmetic lowering often needs only mask and signed. Keep the
    // complete checked arithmetic family when any fallback call was emitted.
    if ["bin(", "cmp(", "cast(", "unary(", "fma("]
        .iter()
        .any(|name| s.contains(name))
    {
        s.push_str(&runtime[bin..]);
    }
    if s.len() > SOURCE_LIMIT {
        return Err("generated source size limit".into());
    }
    Ok(s)
}

/// Generate a self-contained Rust library from a validated module.
pub fn generate(module: &Module) -> Result<String, String> {
    generate_inner(module, true)
}

/// External spans need independent allocation IDs even for small leaf frames.
pub fn generate_for_spans(module: &Module) -> Result<String, String> {
    generate_inner(module, false)
}

fn generate_inner(module: &Module, allow_leaf: bool) -> Result<String, String> {
    let mut s = String::from(
        "#![forbid(unsafe_code)]\n#![allow(dead_code, unused_mut, unused_variables, unused_assignments)]\n",
    );
    s.push_str(include_str!("region.rs"));
    s.push_str(r#"
pub fn run_with_region(name:&str, bytes:&mut [u8], args:&[RegionArg], fuel:u64)->Result<u64,String>{
    call_region::<false>(name,bytes,args,fuel)
}

pub fn run_with_region_pointer(name:&str, bytes:&mut [u8], args:&[RegionArg], fuel:u64)->Result<u64,String>{
    call_region::<true>(name,bytes,args,fuel)
}
"#);
    if module.functions.iter().all(|f| f.variadic) {
        // A library consisting only of guest variadic helpers has no public entry.
        s.push_str(
            r#"
fn call_region<const POINTER:bool>(_: &str, _: &mut [u8], _: &[RegionArg], _: u64) -> Result<u64, String> {
    Err("unknown function".into())
}
pub fn run(_: &str, _: &[u64], _: u64) -> Result<u64, String> {
    Err("unknown function".into())
}
pub fn run_with_buffer(_: &str, _: &mut [u8], _: &[u64], _: u64) -> Result<u64, String> {
    Err("unknown function".into())
}
pub fn run_with_buffer_at<const POS: usize>(_: &str, _: &mut [u8], _: &[u64], _: u64) -> Result<u64, String> {
    Err("unknown function".into())
}
"#,
        );
        s.push_str(PURE_INSTANCE);
        return Ok(s);
    }
    s.push_str(include_str!("buffer_position.rs"));
    let runtime = include_str!("runtime.rs")
        .split("#[cfg(test)]")
        .next()
        .expect("runtime prefix");
    if module.globals.is_empty()
        && module.writable.is_empty()
        && !module.functions.is_empty()
        && module.functions.len() <= 128
        && module.functions.iter().all(|f| {
            !f.variadic
                && f.regs <= 128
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
        return finish_pure(scalar_module(s, module)?, runtime);
    }
    let backend = if module.globals.is_empty() && module.writable.is_empty() {
        dag::emit(&mut s, module)?
    } else {
        dag::Backend::Mixed
    };
    if matches!(backend, dag::Backend::Pure) {
        s.push_str(PURE_DAG_API);
        return finish_pure(s, runtime);
    }
    let leaf = if allow_leaf {
        leaf_layout(module)
    } else {
        None
    };
    let unwind = module
        .functions
        .iter()
        .flat_map(|f| f.blocks.iter().flatten())
        .any(|i| {
            matches!(
                i,
                Inst::Invoke(..) | Inst::Raise(..) | Inst::RaiseTo(..) | Inst::Landing(..)
            )
        });
    if let Some((slots, _)) = leaf {
        let (prefix, _) = runtime
            .split_once("pub(crate) struct Machine")
            .ok_or("missing runtime section")?;
        let offset = runtime
            .find("pub(crate) fn mask(")
            .ok_or("missing runtime section")?;
        s.push_str(prefix);
        writeln!(s, "const STACK_SLOTS: usize = {slots};").unwrap();
        s.push_str(include_str!("leaf_index.rs"));
        s.push_str(include_str!("leaf.rs"));
        s.push_str(&runtime[offset..]);
    } else {
        s.push_str(runtime);
    }
    s.push_str(include_str!("buffer.rs"));
    s.push_str(include_str!("session.rs"));
    s.push_str(
        r#"
pub struct Instance(Session);
impl Instance {
    pub fn new() -> Self { Self(Session::new()) }
    pub fn run(&mut self, name:&str,args:&[u64],fuel:u64)->Result<u64,String>{
        self.0.call(fuel,|m| execute(name,args,m)).map_err(String::from)
    }
}
impl Default for Instance { fn default()->Self { Self::new() } }
"#,
    );
    s.push_str("fn install(m: &mut Machine) -> Trap<()> {\n");
    for (slot, bytes) in module.globals.iter().map(|x| (None, x)).chain(
        module
            .writable
            .iter()
            .enumerate()
            .map(|(i, x)| (Some(i), x)),
    ) {
        // Escape every byte, including source paths, quotes and control bytes.
        if let Some(i) = slot {
            write!(s, "m.install_writable({i},b\"").unwrap();
        } else {
            s.push_str("m.install_global(b\"");
        }
        for byte in bytes {
            write!(s, "\\x{byte:02x}").unwrap();
        }
        s.push_str("\")?;\n");
        if s.len() > SOURCE_LIMIT {
            return Err("generated source size limit".into());
        }
    }
    s.push_str("Ok(())}\n");
    if !module.globals.is_empty() || !module.writable.is_empty() {
        s.push_str("fn direct(_: &str,_: &[u64],_: &mut u64) -> Option<Trap<u64>> {None}\n");
    }
    let mut pairs = String::new();
    if allow_leaf {
        for (id, f) in module.functions.iter().enumerate() {
            if let Some((size, body)) = pair_span_entry(module, id) {
                s.push_str(&body);
                let arity = f.args.len() - 1;
                writeln!(pairs, "    if POS == 0 && name == {:?} && REMELT_PAIR_FITS_{id} && bytes.len() == {size} && args.len() == {arity} {{", f.name).unwrap();
                write!(pairs, "        return remelt_pair_{id}(bytes,[1u64 << 32").unwrap();
                for i in 0..arity {
                    write!(pairs, ",args[{i}]").unwrap();
                }
                pairs.push_str("],fuel).map_err(String::from)\n    }\n");
                if s.len() + pairs.len() > SOURCE_LIMIT {
                    return Err("generated source size limit".into());
                }
            }
        }
    }
    if let Some((_, regs)) = leaf {
        s.push_str(
            &PRELUDE
                .replace("regs: Vec<u64>,", &format!("regs: [u64; {regs}],"))
                .replace("regs: vec![0; count],", &format!("regs: [0; {regs}],")),
        );
    } else if unwind {
        s.push_str(
            &PRELUDE
                .replace(
                    "destination: Option<usize>,",
                    "destination: Option<usize>, handler: Option<usize>,",
                )
                .replace("destination: None,", "destination: None, handler: None,"),
        );
    } else {
        s.push_str(PRELUDE);
    }
    if matches!(backend, dag::Backend::WithViews) {
        s.push_str("    if let Some(value)=direct_positioned::<POS>(name,bytes,args,fuel){return value.map_err(String::from)}\n");
    }
    s.push_str(&pairs);
    s.push_str(EXECUTE);
    if matches!(backend, dag::Backend::WithViews) {
        s.push_str("    if let Some(value)=direct_region::<POINTER>(name,bytes,args,fuel){return value.map_err(String::from)}\n");
    }
    s.push_str(REGION_EXECUTE);
    for (id, f) in module.functions.iter().enumerate() {
        if f.regs > 65536 || f.regs < f.args.len() {
            return Err("invalid register count".into());
        }
        if f.variadic {
            continue;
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
    // Bound the size of each rustc MIR body for large Clang units.
    const GROUP: usize = 32;
    let mut copies = false;
    let mut updates = false;
    let mut hinted = false;
    // Straight-line transforms can have thousands of instructions spread
    // across just a few functions and relatively few branch targets.
    let split = module
        .functions
        .iter()
        .map(|f| f.blocks.len())
        .sum::<usize>()
        > 256
        || module
            .functions
            .iter()
            .flat_map(|f| &f.blocks)
            .map(Vec::len)
            .sum::<usize>()
            > 4096;
    if split {
        s.push_str(
            r#"_=>return Err("unknown function"),};
        loop {
            let step = match (fr.pc.0,fr.pc.1/32) {
"#,
        );
        for (id, f) in module.functions.iter().enumerate() {
            for group in 0..f.blocks.len().div_ceil(GROUP) {
                writeln!(
                    s,
                    "({id},{group})=>step_{id}_{group}(m,&mut callers,&mut phis,fr)?,"
                )
                .unwrap();
            }
        }
        s.push_str(
            r#"_=>return Err("invalid function or block"),};
            match step {
                std::ops::ControlFlow::Break(result)=>return Ok(result),
                std::ops::ControlFlow::Continue(next)=>fr=next,
            }
        }}
"#,
        );
    } else {
        s.push_str(LOOP);
    }
    for (id, f) in module.functions.iter().enumerate() {
        let mut locals = if split {
            block_locals::analyze(f)
        } else {
            Vec::new()
        };
        let mut cached = Vec::new();
        let mut sites = Vec::new();
        let mut paired = false;
        let mut joined = 0;
        let entries = if split {
            other_entries(&f.blocks)
        } else {
            Vec::new()
        };
        for (block, insts) in f.blocks.iter().enumerate() {
            if split && block % GROUP == 0 {
                // Reuse the current helper while the outer dispatch key is unchanged.
                // This also covers call continuations, which must skip entry fuel.
                let group = block / GROUP;
                // A group belongs to one function. Reborrow its register
                // prefix on each dispatch, including after a frame change.
                // This gives rustc constant bounds without copying the file.
                let regs = f.regs;
                writeln!(s,"#[inline(never)] fn step_{id}_{group}(m:&mut Machine,callers:&mut Vec<Frame>,phis:&mut Vec<(usize,u64)>,mut fr:Frame)->Trap<std::ops::ControlFlow<u64,Frame>>{{while fr.pc.0=={id} && fr.pc.1/{GROUP}=={group} {{let r=fr.regs.first_chunk_mut::<{regs}>().ok_or(\"invalid register count\")?;match fr.pc {{").unwrap();
            }
            // Keep each original branch and charge. A selected edge
            // simply reaches its next arm without repeating the PC match.
            let tail = paired;
            paired = split
                && !tail
                && (block + 1) % GROUP != 0
                && local_edge(insts, block + 1)
                && f.blocks
                    .get(block + 1)
                    .is_some_and(|next| local_edge(next, block));
            let repeat = split && !paired && !tail && local_edge(insts, block);
            if paired {
                cached = block_locals::loop_slots(insts, &f.blocks[block + 1], block, &mut locals);
                write!(s, "({id},{block}|{},0) => ", block + 1).unwrap();
                if !cached.is_empty() {
                    s.push_str("{\n");
                    if leaf.is_none() {
                        sites = block_locals::loop_loads(&f.blocks[block + 1], &locals);
                        hinted |= !sites.is_empty();
                        for (index, &(_, base)) in sites.iter().enumerate() {
                            if !sites[..index].iter().any(|&(_, b)| b == base) {
                                writeln!(s, "let _base{base}=m.locate(r[{base}] & 0xffff_ffff_0000_0000,0).ok().map(|x|x.0);").unwrap();
                            }
                        }
                    }
                    for d in &cached {
                        writeln!(s, "let mut _l{d}=r[{d}];").unwrap();
                    }
                }
                writeln!(s, "loop {{ if fr.pc.1 == {block} {{").unwrap();
            } else if repeat {
                writeln!(s, "({id},{block},0) => loop {{").unwrap();
            } else if !tail && joined == 0 {
                writeln!(s, "({id},{block},0) => {{").unwrap();
            }
            let expr = |v| block_locals::source(v, &locals);
            let dest = |d| block_locals::destination(d, &locals);
            writeln!(s, "m.charge({})?;", insts.len()).unwrap();
            // Read every incoming edge from the old register state before committing any value.
            let phis = insts
                .iter()
                .take_while(|i| matches!(i, Inst::Phi(..)))
                .count();
            if phis != 0 && !emit_phi_tuple(&mut s, &insts[..phis], &locals) {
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
            if leaf.is_none() && phis == 2 && copy_loop::emit(&mut s, block, insts).is_some() {
                copies = true;
            }
            let mut store_pos = None;
            for (pos, inst) in insts.iter().enumerate().skip(phis) {
                use Inst::*;
                match *inst {
                    Nop | Fma(..) | Unary(..) | Bin(..) | Cmp(..) | Cast(..) | Select(..) => {
                        scalar_in(&mut s, inst, &locals)
                    }
                    Copy(d, a, n, mv) => {
                        writeln!(s, "m.copy({}, {}, {}, {mv})?;", expr(d), expr(a), expr(n))
                    }
                    Fill(d, v, n) => writeln!(s, "m.fill({}, {}, {})?;", expr(d), expr(v), expr(n)),
                    Unreachable => writeln!(s, r#"return Err("reached unreachable");"#),
                    Freeze(d, v) => writeln!(s, "{}={};", dest(d), expr(v)),
                    Guard(v) => {
                        writeln!(s, r#"if {}!=0{{return Err("poison consumed")}}"#, expr(v))
                    }
                    Malloc(d,n)=>writeln!(s,"r[{d}] = m.heap_alloc({},false)?;",expr(n)),
                    Calloc(d,n,size)=>writeln!(s,r#"r[{d}] = m.heap_alloc({}.checked_mul({}).ok_or("allocation overflow")?,true)?;"#,expr(n),expr(size)),
                    Realloc(d,p,n)=>writeln!(s,"r[{d}] = m.heap_resize({},{})?;",expr(p),expr(n)),
                    Free(p)=>writeln!(s,"m.heap_free({})?;",expr(p)),
                    Alloca(d, n) => writeln!(s, "r[{d}] = m.alloc({n})?;"),
                    StackArray(d, bytes, n) => writeln!(s, "r[{d}] = m.stack_array({bytes},{})?;", expr(n)),
                    StackSave(d) => writeln!(s, "r[{d}] = m.stack_save();"),
                    StackRestore(t) => writeln!(s, "m.stack_restore({},fr.mark)?;", expr(t)),
                    Load(d,w,p) if tail && let Some(&(_,base)) = sites.iter().find(|&&(i,_)| i==pos) => {
                        let load = format!("loop_load::<{}>(m,{},_base{base})?", w / 8, expr(p));
                        if store_pos.is_none() && let Some(delta) = same_location(&insts[pos..], f.regs) {
                            store_pos = Some(pos + delta);
                            writeln!(s, "let (_read,_slot)={load}; {}=_read;", dest(d))
                        } else {
                            writeln!(s, "{} = {load}.0;", dest(d))
                        }
                    }
                    Load(d, w, p)
                        if split && leaf.is_none() && store_pos.is_none()
                            && let Some(offset) = same_location(&insts[pos..], f.regs) =>
                    {
                        store_pos = Some(pos + offset);
                        updates = true;
                        writeln!(s, "let (_read,_slot)=read_for_update::<{}>(m,{})?; {}=_read;", w / 8, expr(p), dest(d))
                    }
                    Store(w, v, p) if store_pos == Some(pos) => {
                        store_pos = None;
                        writeln!(s, "write_update::<{}>(m,{},_slot,{})?;", w / 8, expr(p), expr(v))
                    }
                    // A loop-carried address can change allocation on every lap,
                    // even on direct entry to the second block. Try a probe from
                    // a same-width peer only when the current ID matches.
                    Load(d, w @ (8 | 16 | 32 | 64), p @ Val::Reg(ptr))
                        if tail && !sites.is_empty() && locals[ptr] == block_locals::Binding::Loop
                            && let Some(&(_,base)) = sites.iter().find(|&&(i,_)|
                                matches!(insts[i], Load(_,width,_) if width == w)) =>
                    {
                        let addr = expr(p);
                        writeln!(s, "{} = loop_load::<{}>(m,{addr},_base{base}.filter(|_| {addr} >> 32 == r[{base}] >> 32))?.0;", dest(d), w / 8)
                    }
                    Load(d, w, p) => writeln!(s, "{} = m.load({}, {w})?;", dest(d), expr(p)),
                    Store(w, v, p) => writeln!(s, "m.store({}, {w}, {})?;", expr(p), expr(v)),
                    Gep(d, p, stride, w, i) => {
                        writeln!(s, "{} = gep({}, {stride}, {w}, {})?;", dest(d), expr(p), expr(i))
                    }
                    Br(to) => writeln!(s, "fr.prev = {block}; fr.pc = ({id},{to},0);"),
                    Cond(c, a, b) => writeln!(
                        s,
                        "fr.prev = {block}; fr.pc = ({id},if {} != 0 {{ {a} }} else {{ {b} }},0);",
                        expr(c)
                    ),
                    Phi(..) => return Err("late phi".into()),
                    NumberLiteral(d,io,ref text) => writeln!(s,"r[{d}] = m.write_number({}, {text:?})?;",expr(io)),
                    NumberIo(d,fmt,io,arg) => writeln!(s,"r[{d}] = m.number_io({fmt:?}, {}, {})?;",expr(io),expr(arg)),
                    FormatPath(d,fmt,io,x,y) => writeln!(s,"r[{d}] = m.format_path({fmt:?}, {}, {}, {})?;",expr(io),expr(x),expr(y)),
                    Strtod(d,src,end) => writeln!(s,"r[{d}] = m.strtod({}, {})?;",expr(src),expr(end)),
                    CatchValue(d,v) => writeln!(s,"r[{d}] = m.catch_value({})?;",expr(v)),
                    ExceptionTag(v,tag,n) => writeln!(s,"m.tag_exception({}, {tag}, {n})?;",expr(v)),
                    Landing(d,selector,mask,default) => {
                        writeln!(s, "let Some((object,tag)) = m.enter_pad({mask},{default:?})? else {{").unwrap();
                        s.push_str(UNWIND);
                        if split {
                            s.push_str("return Ok(std::ops::ControlFlow::Continue(fr));");
                        } else {
                            s.push_str("continue;");
                        }
                        writeln!(s, "}}; r[{d}]=object; r[{selector}]=tag;")
                    }
                    RaiseTo(v,_,to) => writeln!(s, "m.exception = Some({}); fr.prev = {block}; fr.pc = ({id},{to},0);", expr(v)),
                    Raise(v) => {
                        writeln!(s,"m.exception = Some({});",expr(v)).unwrap();
                        writeln!(s, "{}", UNWIND)
                    }
                    Call(dest, _, ref args) | Invoke(dest,_,ref args,_,_) | Indirect(dest,_,_,ref args) => {
                        let target=match inst {
                            Call(_,id,_) | Invoke(_,crate::InvokeTarget::Local(id),_,_,_)=>*id,
                            Indirect(_,_,targets,_) | Invoke(_,crate::InvokeTarget::Callback(_,targets),_,_,_)=>*targets.first().ok_or("empty indirect target list")?,
                            _=>unreachable!(),
                        };
                        let callee = module.functions.get(target).ok_or("invalid callee")?;
                        if args.len() != callee.args.len() {
                            return Err("arity mismatch".into());
                        }
                        let resume = pos + 1;
                        s.push_str("if callers.len() >= 63 { return Err(\"call depth\"); }\n");
                        if let Indirect(_,ptr,targets,_) | Invoke(_,crate::InvokeTarget::Callback(ptr,targets),_,_,_)=inst {
                            writeln!(s,"let (id,count)=match {} {{",expr(*ptr)).unwrap();
                            for &id in targets {
                                let f=module.functions.get(id).ok_or("invalid indirect callee")?;
                                writeln!(s,"{}u64=>({id},{}),",crate::function_token(id),f.regs).unwrap();
                            }
                            s.push_str(r#"_=>return Err("invalid indirect target"),};
let mut child=Frame::new(id,count,m.mark());
"#);
                        } else {
                            writeln!(s,"let mut child = Frame::new({target}, {}, m.mark());",callee.regs).unwrap();
                        }
                        for (i, (&a, w)) in args.iter().zip(&callee.args).enumerate() {
                            writeln!(s, "child.regs[{i}] = {} & mask({w});", expr(a)).unwrap();
                        }
                        if let Invoke(_,_,_,normal,exceptional)=inst {
                            writeln!(s,"fr.prev={block}; fr.handler=Some({exceptional}); fr.pc=({id},{normal},0); fr.destination={dest:?}; callers.push(fr); fr=child;")
                        } else {
                            writeln!(s, "fr.destination = {dest:?}; fr.pc.2 = {resume};").unwrap();
                            writeln!(
                                s,
                                "callers.push(fr); fr = child;\n}},\n({id},{block},{resume}) => {{"
                            )
                        }
                    }
                    Ret(val) => {
                        let result = expr(val.unwrap_or(Val::Imm(0)));
                        writeln!(s, "let result = {result} & mask({});", f.ret).unwrap();
                        s.push_str("m.restore(fr.mark);\n");
                        if split {
                            s.push_str("let Some(parent) = callers.pop() else {return Ok(std::ops::ControlFlow::Break(result));};\n");
                        } else {
                            s.push_str("let Some(parent) = callers.pop() else {return Ok(result);};\n");
                        }
                        if unwind {
                            s.push_str("let mut parent = parent; parent.handler = None;\n");
                        }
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
            if paired {
                writeln!(s, "if fr.pc.1 != {} {{ break; }} }}", block + 1).unwrap();
            } else if split
                && !tail
                && !repeat
                && joined < 3
                && !(block + 1).is_multiple_of(GROUP)
                && entries.get(block + 1) == Some(&false)
                && forward_edge(&f.blocks, block)
            {
                // Only the immediately preceding block can enter this arm.
                // A conditional side exit goes through the usual dispatcher.
                if matches!(insts.last(), Some(Inst::Cond(..))) {
                    writeln!(s, "if fr.pc.1 != {} {{ continue; }}", block + 1).unwrap();
                }
                joined += 1;
            } else {
                joined = 0;
                if tail || repeat {
                    let head = if tail { block - 1 } else { block };
                    writeln!(s, "if fr.pc.1 != {head} {{ break; }}").unwrap();
                }
                if tail && !cached.is_empty() {
                    sites.clear();
                    s.push_str("}\n");
                    for d in cached.drain(..) {
                        writeln!(s, "r[{d}]=_l{d};").unwrap();
                        locals[d] = block_locals::Binding::Frame;
                    }
                }
                s.push_str("},\n");
            }
            if split && ((block + 1) % GROUP == 0 || block + 1 == f.blocks.len()) {
                s.push_str(
                    r#"_=>return Err("invalid block"),}}
                    Ok(std::ops::ControlFlow::Continue(fr))}
"#,
                );
            }
        }
    }
    if !split {
        s.push_str(END);
    }
    if hinted {
        s.push_str(include_str!("loop_load.rs"));
    }
    if updates || hinted {
        s.push_str(include_str!("saved_location.rs"));
    }
    if copies {
        s.push_str(include_str!("copy_prefix.rs"));
    }
    if s.len() > SOURCE_LIMIT {
        return Err("generated source size limit".into());
    }
    Ok(s)
}

// Mark destinations that can be entered from anywhere except the
// preceding block. Calls resume inside their own block, which is
// excluded by local_edge. Exception handlers are independent entries.
fn other_entries(blocks: &[Vec<Inst>]) -> Vec<bool> {
    use Inst::*;
    let mut external = vec![false; blocks.len()];
    for (from, body) in blocks.iter().enumerate() {
        let mut mark = |to| {
            if to != from + 1
                && let Some(slot) = external.get_mut(to)
            {
                *slot = true;
            }
        };
        for inst in body {
            match *inst {
                Br(to) | RaiseTo(_, _, to) => mark(to),
                Cond(_, a, b) | Invoke(_, _, _, a, b) => {
                    mark(a);
                    mark(b);
                }
                _ => {}
            }
        }
    }
    external
}

// Join only ordinary branch bodies. Preserve the existing local-loop
// lowering for a self-edge or reciprocal pair in the next position.
fn forward_edge(blocks: &[Vec<Inst>], block: usize) -> bool {
    let next = block + 1;
    let body = &blocks[next];
    let Some(Inst::Br(to) | Inst::Cond(_, to, _)) = body.last() else {
        return false;
    };
    local_edge(&blocks[block], next)
        && local_edge(body, *to)
        && !blocks[block]
            .iter()
            .chain(body)
            .any(|i| matches!(i, Inst::Ret(..)))
        && !local_edge(body, next)
        && !(local_edge(body, next + 1)
            && blocks
                .get(next + 1)
                .is_some_and(|other| local_edge(other, next)))
}

// Call continuations and unwind pads can change the frame or resume
// position inside a block. Only ordinary branches stay in a local loop.
fn local_edge(insts: &[Inst], target: usize) -> bool {
    let branches = match insts.last() {
        Some(Inst::Br(to)) => *to == target,
        Some(Inst::Cond(_, yes, no)) => *yes == target || *no == target,
        _ => false,
    };
    branches
        && !insts.iter().any(|i| {
            matches!(
                i,
                Inst::Call(..)
                    | Inst::Indirect(..)
                    | Inst::Invoke(..)
                    | Inst::Landing(..)
                    | Inst::Raise(..)
                    | Inst::RaiseTo(..)
            )
        })
}

// Only pure register operations and loads can intervene. In particular
// no call, allocation, restore or storage update may invalidate the slot.
// Track redefinitions explicitly, including in hand-built non-SSA modules.
fn same_location(insts: &[Inst], regs: usize) -> Option<usize> {
    use Inst::*;
    let Load(dst, width @ (8 | 16 | 32 | 64), Val::Reg(ptr)) = *insts.first()? else {
        return None;
    };
    if dst == ptr || dst >= regs || ptr >= regs {
        return None;
    }
    for (index, inst) in insts.iter().enumerate().take(13).skip(1) {
        if !block_locals::in_frame(inst, regs) {
            return None;
        }
        match *inst {
            Store(w, _, Val::Reg(p)) if w == width && p == ptr => return Some(index),
            Bin(d, ..) | Cast(d, ..) | Gep(d, ..) | Load(d, ..) if d != ptr => {}
            _ => break,
        }
    }
    None
}

// Rust destructuring assignment evaluates the complete RHS before touching
// the destinations. Match the predecessor just once for a small parallel
// copy. Keep the vector path for wide groups or differing edge orders.
fn tuple_shape(group: &[Inst]) -> bool {
    let Some(Inst::Phi(_, first)) = group.first() else {
        return false;
    };
    group.len() <= 16
        && group.iter().skip(1).all(|inst| {
            matches!(inst, Inst::Phi(_, edges) if edges.len() == first.len()
            && edges.iter().zip(first).all(|(a,b)| a.0 == b.0))
        })
}

fn emit_phi_tuple(s: &mut String, group: &[Inst], locals: &[block_locals::Binding]) -> bool {
    if !tuple_shape(group) {
        return false;
    }
    let Inst::Phi(_, first) = &group[0] else {
        return false;
    };
    s.push('(');
    for inst in group {
        if let Inst::Phi(dst, _) = inst {
            write!(s, "{},", block_locals::destination(*dst, locals)).unwrap();
        }
    }
    s.push_str(")=match fr.prev {\n");
    for (i, (from, _)) in first.iter().enumerate() {
        write!(s, "{from}=>(").unwrap();
        for inst in group {
            if let Inst::Phi(_, edges) = inst {
                write!(s, "{},", block_locals::source(edges[i].1, locals)).unwrap();
            }
        }
        s.push_str("),\n");
    }
    s.push_str("_=>return Err(\"phi edge\"),};\n");
    true
}

fn scalar(s: &mut String, inst: &Inst) -> std::fmt::Result {
    scalar_in(s, inst, &[])
}

fn scalar_in(s: &mut String, inst: &Inst, locals: &[block_locals::Binding]) -> std::fmt::Result {
    use Inst::*;
    let expr = |v| block_locals::source(v, locals);
    let dest = |d| block_locals::destination(d, locals);
    match *inst {
        Nop => Ok(()),
        Fma(d, w, a, b, c) => {
            writeln!(
                s,
                "{} = fma({w},{},{},{})?;",
                dest(d),
                expr(a),
                expr(b),
                expr(c)
            )
        }
        Unary(d, ref op, w @ (32 | 64), a) if op == "fneg" => {
            let sign = 1u64 << (w - 1);
            writeln!(s, "{} = ({} & mask({w})) ^ {sign}u64;", dest(d), expr(a))
        }
        Unary(d, ref op, w @ 1..=64, a)
            if matches!(op.as_str(), "ctpop" | "ctlz" | "cttz" | "bitreverse")
                || (op == "bswap" && w % 16 == 0) =>
        {
            // Use a native lane where possible. For odd widths, mask before
            // counting and discard the padding after reversing the bits.
            let value = expr(a);
            let method = match op.as_str() {
                "ctpop" => "count_ones",
                "ctlz" => "leading_zeros",
                "cttz" => "trailing_zeros",
                "bitreverse" => "reverse_bits",
                _ => "swap_bytes",
            };
            if matches!(w, 8 | 16 | 32 | 64) {
                return writeln!(s, "{} = u64::from(({value} as u{w}).{method}());", dest(d));
            }
            let adjust = match op.as_str() {
                "ctpop" => String::new(),
                "ctlz" => format!(" - {}", 64 - w),
                "cttz" => format!(".min({w})"),
                _ => format!(" >> {}", 64 - w),
            };
            writeln!(
                s,
                "{} = u64::from(({value} & mask({w})).{method}(){adjust});",
                dest(d)
            )
        }
        Unary(d, ref op, w, a) => writeln!(s, "{} = unary({op:?}, {w}, {})?;", dest(d), expr(a)),
        // Preserve the original precision and evaluation order, including the
        // explicit seed and every rounding step of ordered vector reductions.
        Bin(d, ref op, w @ (32 | 64), a, b)
            if matches!(op.as_str(), "fadd" | "fsub" | "fmul" | "fdiv" | "frem") =>
        {
            let symbol = match op.as_str() {
                "fadd" => "+",
                "fsub" => "-",
                "fmul" => "*",
                "fdiv" => "/",
                _ => "%",
            };
            let lhs = expr(a);
            let rhs = expr(b);
            if w == 32 {
                writeln!(
                    s,
                    "{} = u64::from((f32::from_bits({lhs} as u32) {symbol} f32::from_bits({rhs} as u32)).to_bits());",
                    dest(d)
                )
            } else {
                writeln!(
                    s,
                    "{} = (f64::from_bits({lhs}) {symbol} f64::from_bits({rhs})).to_bits();",
                    dest(d)
                )
            }
        }
        Bin(d, ref op, w, a, b) if matches!(op.as_str(), "add" | "sub" | "mul") => {
            writeln!(
                s,
                "{} = {}.wrapping_{op}({}) & mask({w});",
                dest(d),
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
                "{} = ({} {symbol} {}) & mask({w});",
                dest(d),
                expr(a),
                expr(b)
            )
        }
        Cmp(d, ref op, w @ (32 | 64), a, b) if op.starts_with('f') => {
            // Ordered inequality must exclude NaNs. Unordered predicates can
            // negate the complementary ordered relation, including for NaNs.
            let predicate = match op.as_str() {
                "ffalse" => "false",
                "ftrue" => "true",
                "ford" => "!x.is_nan() && !y.is_nan()",
                "funo" => "x.is_nan() || y.is_nan()",
                "foeq" => "x == y",
                "fone" => "!x.is_nan() && !y.is_nan() && x != y",
                "folt" => "x < y",
                "fole" => "x <= y",
                "fogt" => "x > y",
                "foge" => "x >= y",
                "fueq" => "x.is_nan() || y.is_nan() || x == y",
                "fune" => "x != y",
                "fult" => "!(x >= y)",
                "fule" => "!(x > y)",
                "fugt" => "!(x <= y)",
                "fuge" => "!(x < y)",
                _ => return writeln!(s, "{}=cmp({op:?},{w},{},{})?;", dest(d), expr(a), expr(b)),
            };
            let bits = if w == 32 { " as u32" } else { "" };
            writeln!(
                s,
                "{} = {{let x=f{w}::from_bits({}{bits});let y=f{w}::from_bits({}{bits});u64::from({predicate})}};",
                dest(d),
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
                _ => return writeln!(s, "{}=cmp({op:?},{w},{},{})?;", dest(d), expr(a), expr(b)),
            };
            let value = |v| {
                if op.starts_with('s') {
                    format!("signed({}, {w})", expr(v))
                } else {
                    format!("({} & mask({w}))", expr(v))
                }
            };
            writeln!(
                s,
                "{} = u64::from({} {symbol} {});",
                dest(d),
                value(a),
                value(b)
            )
        }
        Bin(d, ref op, w, a, b) if matches!(op.as_str(), "smin" | "smax" | "umin" | "umax") => {
            let method = if op.ends_with("min") { "min" } else { "max" };
            if op.starts_with('s') {
                writeln!(
                    s,
                    "{} = (signed({}, {w}).{method}(signed({}, {w})) as u64) & mask({w});",
                    dest(d),
                    expr(a),
                    expr(b)
                )
            } else {
                writeln!(
                    s,
                    "{} = ({} & mask({w})).{method}({} & mask({w}));",
                    dest(d),
                    expr(a),
                    expr(b)
                )
            }
        }
        Bin(d, ref op, w @ 1..=64, a, b) if matches!(op.as_str(), "uadd.sat" | "usub.sat") => {
            let lhs = expr(a);
            let rhs = expr(b);
            // Saturation at the u64 limit precedes the narrower guest limit.
            // Subtraction already stays below the masked first operand.
            if op == "uadd.sat" {
                writeln!(
                    s,
                    "{} = ({lhs} & mask({w})).saturating_add({rhs} & mask({w})).min(mask({w}));",
                    dest(d)
                )
            } else {
                writeln!(
                    s,
                    "{} = ({lhs} & mask({w})).saturating_sub({rhs} & mask({w}));",
                    dest(d)
                )
            }
        }
        Bin(d, ref op, w, a, b) if matches!(op.as_str(), "udiv" | "urem") => {
            let method = if op == "udiv" {
                "checked_div"
            } else {
                "checked_rem"
            };
            writeln!(
                s,
                "{} = ({} & mask({w})).{method}({} & mask({w})).ok_or(\"division by zero\")?;",
                dest(d),
                expr(a),
                expr(b)
            )
        }
        Bin(d, ref op, w, a, Val::Imm(b))
            if matches!(op.as_str(), "sdiv" | "srem") && crate::runtime::signed(b, w) > 0 =>
        {
            let symbol = if op == "sdiv" { "/" } else { "%" };
            let denominator = crate::runtime::signed(b, w);
            writeln!(
                s,
                "{} = ((signed({}, {w}) {symbol} {denominator}i64) as u64) & mask({w});",
                dest(d),
                expr(a)
            )
        }
        Bin(d, ref op, w, a, Val::Imm(b))
            if matches!(op.as_str(), "ashr" | "lshr" | "shl") && b < u64::from(w.min(64)) =>
        {
            match op.as_str() {
                "ashr" => writeln!(
                    s,
                    "{} = ((signed({}, {w}) >> {b}) as u64) & mask({w});",
                    dest(d),
                    expr(a)
                ),
                "lshr" => writeln!(s, "{} = ({} & mask({w})) >> {b};", dest(d), expr(a)),
                _ => writeln!(s, "{} = ({} << {b}) & mask({w});", dest(d), expr(a)),
            }
        }
        Cast(d, ref op, w, a, out) if op == "sext" => writeln!(
            s,
            "{} = (signed({}, {w}) as u64) & mask({out});",
            dest(d),
            expr(a)
        ),
        Cast(d, ref op, w, a, out) if op == "zext" || op == "trunc" => {
            writeln!(s, "{} = {} & mask({});", dest(d), expr(a), w.min(out))
        }
        Bin(d, ref op, w, a, b) => {
            writeln!(
                s,
                "{} = bin({op:?}, {w}, {}, {})?;",
                dest(d),
                expr(a),
                expr(b)
            )
        }
        Cast(d, ref op, w, a, out) => {
            writeln!(s, "{} = cast({op:?}, {w}, {}, {out})?;", dest(d), expr(a))
        }
        Select(d, c, a, b) => writeln!(
            s,
            "{} = if {} != 0 {{ {} }} else {{ {} }};",
            dest(d),
            expr(c),
            expr(a),
            expr(b)
        ),

        _ => unreachable!("only scalar operations"),
    }
}

// Stable within a generated module only. Never interpolate LLVM names
// as Rust identifiers. The array length makes arity a compile-time check.
fn entry_header(out: &mut String, id: usize, f: &crate::Function) {
    writeln!(out, "pub const NAME_{id}: &str = {:?};", f.name).unwrap();
    writeln!(
        out,
        "#[inline] pub fn entry_{id}(args:&[u64;{}], fuel:u64)->Result<u64,&'static str>{{",
        f.args.len()
    )
    .unwrap();
}

// Small straight-line modules need no heap frame, call stack or block dispatch.
fn scalar_module(mut s: String, module: &Module) -> Result<String, String> {
    if module.functions.len() <= 4 {
        s.push_str("#[inline]\n");
    }
    s.push_str(
        r#"
pub fn run(name:&str,args:&[u64],fuel:u64) -> Result<u64,String> {
    match name {
"#,
    );
    for (id, f) in module.functions.iter().enumerate() {
        writeln!(s, r#"{:?} => entry_{id}(args.try_into().map_err(|_| "argument count")?,fuel).map_err(String::from),"#, f.name).unwrap();
    }
    s.push_str("_=>Err(\"unknown function\".into()),\n}\n}\n");
    for (id, f) in module.functions.iter().enumerate() {
        entry_header(&mut s, id, f);
        writeln!(
            s,
            "if fuel < {} {{ return Err(\"out of fuel\"); }}",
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
        s.push_str("}\n");
    }
    s.push_str("fn region_entry(name:&str, words:&[u64], fuel:&mut u64)->Trap<u64>{match name {\n");
    for (id, f) in module.functions.iter().enumerate() {
        writeln!(s, r#"{:?} => {{let value = entry_{id}(words.try_into().map_err(|_| "argument count")?,*fuel)?; *fuel -= {}; Ok(value)}},"#, f.name, f.blocks[0].len()).unwrap();
    }
    s.push_str("_=>Err(\"unknown function\"),}}\n");
    // The entire body is one charged block. Preserve transfer error ordering
    // without constructing a machine or allocating a guest copy of the slice.
    s.push_str(
        r#"
pub fn run_with_buffer(name:&str,bytes:&mut [u8],args:&[u64],fuel:u64)->Result<u64,String>{
    run_with_buffer_at::<0>(name,bytes,args,fuel)
}

#[inline]
pub fn run_with_buffer_at<const POS: usize>(name:&str,bytes:&mut [u8],args:&[u64],fuel:u64)->Result<u64,String>{
    fn invoke<const N:usize,const INDEX:usize>(
        entry:fn(&[u64;N],u64)->Trap<u64>, len:usize, args:&[u64], fuel:u64, cost:u64
    )->Trap<u64>{
        if args.len() >= 65536 { return Err("argument count"); }
        let size = len as u64;
        let budget = fuel.checked_sub(size).ok_or("out of fuel")?;
        if len > MEMORY_LIMIT { return Err("memory limit"); }
        let mut all = [0u64;N];
        let (pointer, tail) = all.split_first_mut().ok_or("argument count")?;
        if tail.len() != args.len() { return Err("argument count"); }
        *pointer = 1u64 << 32;
        tail.copy_from_slice(args);
        if INDEX != 0 { position_buffer(&mut all, INDEX)?; }
        let value = entry(&all, budget)?;
        budget.checked_sub(cost).and_then(|n| n.checked_sub(size)).ok_or("out of fuel")?;
        Ok(value)
    }
    match name {
"#,
    );
    for (id, f) in module.functions.iter().enumerate() {
        writeln!(
            s,
            r#"{:?} => invoke::<{},POS>(entry_{id},bytes.len(),args,fuel,{}),"#,
            f.name,
            f.args.len(),
            f.blocks[0].len()
        )
        .unwrap();
    }
    s.push_str("_=>Err(\"unknown function\"),\n}.map_err(String::from)\n}\n");
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::generate;

    #[test]
    fn scalar_runtime_accepts_both_checkout_line_endings() {
        let lf = include_str!("runtime.rs").replace("\r\n", "\n");
        let crlf = lf.replace('\n', "\r\n");
        for prefix in ["", "fn calls_bin() {}"] {
            let a = super::finish_pure(prefix.into(), &lf).unwrap();
            let b = super::finish_pure(prefix.into(), &crlf).unwrap();
            assert_eq!(a.replace("\r\n", "\n"), b.replace("\r\n", "\n"));
            assert!(!a.trim_end().ends_with("#[inline]"));
        }
    }
    use crate::parser::parse;

    #[test]
    fn register_only_backends_omit_guest_memory_but_keep_checked_arithmetic() {
        for (body, checked) in [
            ("%r = add i32 %x, 3\nret i32 %r", false),
            ("%r = udiv i32 42, %x\nret i32 %r", true),
            ("br label %finish\nfinish:\nret i32 %x", false),
            (
                "br label %finish\nfinish:\n%r = srem i32 21, %x\nret i32 %r",
                true,
            ),
        ] {
            let m = parse(&format!("define i32 @f(i32 %x) {{\n{body}\n}}")).unwrap();
            let code = generate(&m).unwrap();
            assert!(!code.contains("struct Machine"));
            assert!(!code.contains("fn heap_alloc"));
            assert!(!code.contains("fn gep("));
            if body.contains("udiv") {
                assert!(code.contains("checked_div("));
                assert!(!code.contains("fn bin("));
            } else {
                assert_eq!(code.contains("fn bin("), checked);
            }
            assert!(code.contains("fn run_with_buffer("));
        }
    }
}
