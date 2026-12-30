//! Block interpreter. Only pass modules returned by the validating frontend.
use crate::{Inst::*, Module, Val, runtime::*};

pub fn run(module: &Module, name: &str, args: &[u64], fuel: u64) -> Result<u64, String> {
    let id = module
        .functions
        .iter()
        .position(|f| !f.variadic && f.name == name)
        .ok_or("unknown function")?;
    eval(module, id, args, &mut Machine::new(fuel), 0).map_err(String::from)
}
fn eval(module: &Module, id: usize, args: &[u64], m: &mut Machine, depth: usize) -> Trap<u64> {
    if depth == 0 && m.first_entry() {
        for bytes in &module.globals {
            m.install_global(bytes)?
        }
        for (i, bytes) in module.writable.iter().enumerate() {
            m.install_writable(i as u32, bytes)?;
        }
    }
    let f = &module.functions[id];
    if args.len() != f.args.len() {
        return Err("argument count");
    }
    let mut regs = vec![0u64; f.regs];
    for (i, (&a, &w)) in args.iter().zip(&f.args).enumerate() {
        regs[i] = a & mask(w)
    }
    let mark = m.mark();
    let mut prev = usize::MAX;
    let mut pc = 0;
    let mut phis = vec![];
    'blocks: loop {
        let block = &f.blocks[pc];
        m.charge(block.len() as u64)?;
        let mut start = 0;
        for inst in block {
            let Phi(dst, arms) = inst else { break };
            let v = arms.iter().find(|(p, _)| *p == prev).ok_or("phi edge")?.1;
            phis.push((*dst, read(&regs, v)));
            start += 1;
        }
        for (d, v) in phis.drain(..) {
            regs[d] = v;
        }
        for inst in &block[start..] {
            let r = |v: &Val| read(&regs, *v);
            match inst {
                Nop => (),
                Freeze(d, v) => regs[*d] = r(v),
                Guard(v) => {
                    if r(v) != 0 {
                        return Err("poison consumed");
                    }
                }
                Unreachable => return Err("reached unreachable"),
                Fma(d, w, a, b, c) => regs[*d] = fma(*w, r(a), r(b), r(c))?,
                Unary(d, op, w, v) => regs[*d] = unary(op, *w, r(v))?,
                Copy(d, s, n, mv) => m.copy(r(d), r(s), r(n), *mv)?,
                Fill(d, v, n) => m.fill(r(d), r(v), r(n))?,
                Bin(d, op, w, a, b) => regs[*d] = bin(op, *w, r(a), r(b))?,
                Cmp(d, op, w, a, b) => regs[*d] = cmp(op, *w, r(a), r(b))?,
                Cast(d, op, w, a, out) => regs[*d] = cast(op, *w, r(a), *out)?,
                Select(d, c, a, b) => regs[*d] = if r(c) != 0 { r(a) } else { r(b) },
                Malloc(d, n) => regs[*d] = m.heap_alloc(r(n), false)?,
                Calloc(d, n, size) => {
                    regs[*d] = m.heap_alloc(
                        r(n).checked_mul(r(size)).ok_or("allocation overflow")?,
                        true,
                    )?
                }
                Realloc(d, p, n) => regs[*d] = m.heap_resize(r(p), r(n))?,
                Free(p) => m.heap_free(r(p))?,
                Alloca(d, n) => regs[*d] = m.alloc(*n as u64)?,
                StackArray(d, bytes, n) => regs[*d] = m.stack_array(*bytes as u64, r(n))?,
                StackSave(d) => regs[*d] = m.stack_save(),
                StackRestore(token) => m.stack_restore(r(token), mark)?,
                Load(d, w, p) => regs[*d] = m.load(r(p), *w)?,
                Store(w, v, p) => m.store(r(p), *w, r(v))?,
                Gep(d, p, s, w, i) => regs[*d] = gep(r(p), *s, *w, r(i))?,
                NumberLiteral(d, io, text) => regs[*d] = m.write_number(r(io), text)?,
                NumberIo(d, fmt, io, arg) => regs[*d] = m.number_io(fmt, r(io), r(arg))?,
                FormatPath(d, fmt, io, x, y) => regs[*d] = m.format_path(fmt, r(io), r(x), r(y))?,
                Strtod(d, src, end) => regs[*d] = m.strtod(r(src), r(end))?,
                CatchValue(d, v) => regs[*d] = m.catch_value(r(v))?,
                ExceptionTag(v, tag, n) => m.tag_exception(r(v), *tag, *n)?,
                Landing(dst, selector, mask, default) => {
                    let Some((ptr, tag)) = m.enter_pad(*mask, *default)? else {
                        return Err("uncaught exception");
                    };
                    regs[*dst] = ptr;
                    regs[*selector] = tag;
                }
                RaiseTo(object, _, target) => {
                    m.exception = Some(r(object));
                    prev = pc;
                    pc = *target;
                    continue 'blocks;
                }
                Raise(object) => {
                    m.exception = Some(r(object));
                    return Err("uncaught exception");
                }
                Invoke(d, target, args, normal, exceptional) => {
                    if depth >= 63 {
                        return Err("call depth");
                    }
                    let target = match target {
                        crate::InvokeTarget::Local(id) => *id,
                        crate::InvokeTarget::Callback(ptr, targets) => targets
                            .iter()
                            .copied()
                            .find(|&id| crate::function_token(id) == r(ptr))
                            .ok_or("invalid indirect target")?,
                    };
                    let values: Vec<_> = args.iter().map(r).collect();
                    let boundary = m.mark();
                    prev = pc;
                    pc = match eval(module, target, &values, m, depth + 1) {
                        Ok(value) => {
                            if let Some(dst) = d {
                                regs[*dst] = value;
                            }
                            *normal
                        }
                        Err("uncaught exception") if m.exception.is_some() => {
                            // Restore the entire suffix, including ordinary calls
                            // between this handler and the throwing guest frame.
                            m.restore(boundary);
                            *exceptional
                        }
                        Err(trap) => return Err(trap),
                    };
                    continue 'blocks;
                }
                // Like generated frames, check capacity before resolving a callback.
                Call(..) | Indirect(..) if depth >= 63 => return Err("call depth"),
                Indirect(d, ptr, targets, vs) => {
                    let fid = targets
                        .iter()
                        .copied()
                        .find(|&id| crate::function_token(id) == r(ptr))
                        .ok_or("invalid indirect target")?;
                    let vals: Vec<_> = vs.iter().map(r).collect();
                    let result = eval(module, fid, &vals, m, depth + 1)?;
                    if let Some(dst) = d {
                        regs[*dst] = result;
                    }
                }
                Call(d, fid, vs) => {
                    let vals: Vec<_> = vs.iter().map(r).collect();
                    let ret = eval(module, *fid, &vals, m, depth + 1)?;
                    if let Some(dst) = d {
                        regs[*dst] = ret
                    }
                }
                Br(_) | Cond(..) => {
                    let next = match inst {
                        Br(t) => *t,
                        Cond(c, a, b) => {
                            if r(c) != 0 {
                                *a
                            } else {
                                *b
                            }
                        }
                        _ => unreachable!(),
                    };
                    prev = pc;
                    pc = next;
                    continue 'blocks;
                }
                Ret(v) => {
                    m.restore(mark);
                    return Ok(v.as_ref().map(r).unwrap_or(0) & mask(f.ret));
                }
                Phi(..) => return Err("misplaced phi"),
            }
        }
        return Err("missing terminator");
    }
}
fn read(regs: &[u64], v: Val) -> u64 {
    match v {
        Val::Reg(i) => regs[i],
        Val::Imm(x) => x,
        Val::Poison => unreachable!("frontend must lower poison"),
    }
}

include!("buffer.rs");
include!("buffer_position.rs");
include!("region.rs");

/// Marshal any number of potentially overlapping slices in a single region.
pub fn run_with_region(
    module: &Module,
    name: &str,
    bytes: &mut [u8],
    args: &[RegionArg],
    fuel: u64,
) -> Result<u64, String> {
    call_region::<false>(module, name, bytes, args, fuel)
}

/// Accept only null or a pointer into the staged region, including one-past.
/// Return u64::MAX for null or a byte offset for a successful pointer.
pub fn run_with_region_pointer(
    module: &Module,
    name: &str,
    bytes: &mut [u8],
    args: &[RegionArg],
    fuel: u64,
) -> Result<u64, String> {
    call_region::<true>(module, name, bytes, args, fuel)
}

fn call_region<const POINTER: bool>(
    module: &Module,
    name: &str,
    bytes: &mut [u8],
    args: &[RegionArg],
    fuel: u64,
) -> Result<u64, String> {
    if module.functions.iter().all(|f| f.variadic) {
        return Err("unknown function".into());
    }
    let size = bytes.len() as u64;
    with_buffer(bytes, &[], fuel, |m, base| {
        region_words(args, base[0], size, |words| {
            let id = module
                .functions
                .iter()
                .position(|f| !f.variadic && f.name == name)
                .ok_or("unknown function")?;
            let value = eval(module, id, words, m, 0)?;
            if POINTER {
                region_result(value, base[0], size)
            } else {
                Ok(value)
            }
        })
    })
    .map_err(String::from)
}

/// Place a fresh copy of a byte buffer in the first argument, then copy it
/// back on success. Pass additional scalar arguments (including length) explicitly.
pub fn run_with_buffer(
    module: &Module,
    name: &str,
    bytes: &mut [u8],
    args: &[u64],
    fuel: u64,
) -> Result<u64, String> {
    run_with_buffer_at(module, name, bytes, args, fuel, 0)
}

/// Supply the buffer pointer at a zero-based argument index. The scalar
/// slice omits that pointer and retains the other arguments in order.
pub fn run_with_buffer_at(
    module: &Module,
    name: &str,
    bytes: &mut [u8],
    args: &[u64],
    fuel: u64,
    index: usize,
) -> Result<u64, String> {
    let id = module
        .functions
        .iter()
        .position(|f| !f.variadic && f.name == name)
        .ok_or("unknown function")?;
    with_buffer(bytes, args, fuel, |m, all| {
        if index != 0 {
            position_buffer(all, index)?;
        }
        eval(module, id, all, m, 0)
    })
    .map_err(String::from)
}

include!("session.rs");

/// Retain the guest heap and globals between successful calls.
pub struct Instance<'a> {
    module: &'a Module,
    session: Session,
}

impl<'a> Instance<'a> {
    pub fn new(module: &'a Module) -> Self {
        Self {
            module,
            session: Session::new(),
        }
    }

    /// Any error closes this instance. A fresh instance starts from initial data.
    pub fn run(&mut self, name: &str, args: &[u64], fuel: u64) -> Result<u64, String> {
        self.session
            .call(fuel, |m| {
                let id = self
                    .module
                    .functions
                    .iter()
                    .position(|f| !f.variadic && f.name == name)
                    .ok_or("unknown function")?;
                eval(self.module, id, args, m, 0)
            })
            .map_err(String::from)
    }
}
