//! Emit bounded scalar functions in reverse postorder. A branch
//! assigns the incoming PHIs on its edge before control reaches the target.
use super::{Inst, Module, SOURCE_LIMIT, expr, scalar};
use crate::Function;
use std::fmt::Write;

#[path = "counted.rs"]
mod counted;

struct Plan {
    blocks: Vec<usize>,
    rank: Vec<usize>,
    cyclic: bool,
    borrowed: bool,
    loops: Vec<Option<counted::Counted>>,
}

// The 64-block eligibility limit also bounds the recursion depth.
fn visit(b: usize, edges: &[Vec<usize>], seen: &mut [bool], post: &mut Vec<usize>) {
    if seen[b] {
        return;
    }
    seen[b] = true;
    for &next in &edges[b] {
        visit(next, edges, seen, post);
    }
    post.push(b);
}

fn order(f: &Function, include_single: bool) -> Option<Plan> {
    if f.variadic
        || !(1..=64).contains(&f.blocks.len())
        || f.args.len() > 128
        || f.regs < f.args.len()
    {
        return None;
    }
    let borrowed = f
        .blocks
        .iter()
        .flatten()
        .any(|i| matches!(i, Inst::Load(..)));
    // Unrolled read-only loops need scratch registers for each address and
    // loaded value. Keep the argument staging bound independent of them.
    if f.regs > if borrowed { 512 } else { 128 } {
        return None;
    }
    if borrowed && f.args.is_empty() || !include_single && !borrowed && f.blocks.len() == 1 {
        return None;
    }
    let mut edges = vec![Vec::new(); f.blocks.len()];
    for (b, body) in f.blocks.iter().enumerate() {
        for inst in body {
            match inst {
                Inst::Br(t) => edges[b].push(*t),
                Inst::Cond(_, a, c) => edges[b].extend([*a, *c]),
                Inst::Load(_, 1..=64, _) | Inst::Gep(..) if borrowed => (),
                Inst::Nop
                | Inst::Fma(..)
                | Inst::Unary(..)
                | Inst::Bin(..)
                | Inst::Cmp(..)
                | Inst::Cast(..)
                | Inst::Select(..)
                | Inst::Phi(..)
                | Inst::Ret(..) => (),
                _ => return None,
            }
        }
        for &t in &edges[b] {
            if t == 0 || t >= f.blocks.len() {
                return None;
            }
        }
    }
    let mut blocks = Vec::new();
    visit(0, &edges, &mut vec![false; edges.len()], &mut blocks);
    if blocks.len() != edges.len() {
        return None;
    }
    blocks.reverse();
    let mut rank = vec![0; blocks.len()];
    for (pos, &b) in blocks.iter().enumerate() {
        rank[b] = pos;
    }
    let loops: Vec<_> = f
        .blocks
        .iter()
        .enumerate()
        .map(|(b, body)| counted::recognize(b, body))
        .collect();
    let cyclic = edges.iter().enumerate().any(|(b, targets)| {
        targets
            .iter()
            .any(|&t| rank[t] <= rank[b] && (t != b || loops[b].is_none()))
    });
    Some(Plan {
        blocks,
        rank,
        cyclic,
        borrowed,
        loops,
    })
}

fn edge(out: &mut String, f: &Function, b: usize, t: usize, plan: &Plan) -> Result<(), String> {
    assign_phis(out, f, b, t)?;
    if !plan.cyclic {
        writeln!(out, "break 'b{t};").unwrap();
        return Ok(());
    }
    if plan.borrowed {
        counted::emit_scan(out, f, b, t);
    }
    writeln!(out, "pc={t};").unwrap();
    if plan.rank[t] <= plan.rank[b] {
        out.push_str("continue;\n");
    }
    Ok(())
}

fn assign_phis(out: &mut String, f: &Function, b: usize, t: usize) -> Result<(), String> {
    let mut writes = Vec::new();
    for i in &f.blocks[t] {
        let Inst::Phi(dst, items) = i else { break };
        let (_, v) = items
            .iter()
            .find(|(from, _)| *from == b)
            .ok_or("missing phi edge")?;
        writeln!(out, "let p{dst}={};", expr(*v)).unwrap();
        writes.push(dst);
    }
    for dst in writes {
        writeln!(out, "r[{dst}]=p{dst};").unwrap()
    }
    Ok(())
}

pub(super) enum Backend {
    Pure,
    Mixed,
    WithViews,
}

pub(super) fn emit(out: &mut String, module: &Module) -> Result<Backend, String> {
    // Keep small symbol tables visible to callers with a constant name.
    if module.functions.len() <= 4 {
        out.push_str("#[inline(always)]\n");
    }
    out.push_str(
        "fn direct(name:&str,args:&[u64],fuel:&mut u64)->Option<Trap<u64>>{match name {\n",
    );
    let mut items = vec![];
    for (id, f) in module.functions.iter().enumerate() {
        if let Some(plan) = order(f, false) {
            if !plan.borrowed {
                writeln!(out, "{:?}=>Some(dag{id}(args,fuel)),", f.name).unwrap();
            }
            items.push((id, f, plan));
        }
    }
    out.push_str("_=>None,}}\n");
    let borrowed = items.iter().any(|(_, _, plan)| plan.borrowed);
    let complete = !borrowed && !items.is_empty() && items.len() == module.functions.len();
    if borrowed {
        out.push_str(include_str!("borrowed.rs"));
        for (signature, call) in [
            (
                "direct_positioned<const POS:usize>(name:&str,bytes:&[u8],args:&[u64]",
                "view_positioned",
            ),
            (
                "direct_region<const POINTER:bool>(name:&str,bytes:&[u8],args:&[RegionArg]",
                "view_region::<POINTER>",
            ),
        ] {
            // Expose constant names to downstream crates for small dispatch tables.
            if items.len() <= 4 {
                out.push_str("#[inline(always)]\n");
            }
            writeln!(
                out,
                "fn {signature},fuel:u64)->Option<Trap<u64>>{{match name {{"
            )
            .unwrap();
            for (id, f, plan) in &items {
                if plan.borrowed {
                    let call = if call == "view_positioned" {
                        format!("view_positioned::<POS,{}>", f.args.len())
                    } else {
                        call.to_owned()
                    };
                    writeln!(out, "{:?}=>Some({call}(bytes,args,fuel,view{id})),", f.name).unwrap();
                }
            }
            out.push_str("_=>None,}}\n");
        }
    }
    emit_items(out, module, items)?;
    Ok(if complete {
        Backend::Pure
    } else if borrowed {
        Backend::WithViews
    } else {
        Backend::Mixed
    })
}

// A selected direct entry has no dynamic name dispatch or fallback machine.
pub(super) fn emit_selected(out: &mut String, module: &Module, id: usize) -> Result<(), String> {
    let f = &module.functions[id];
    let plan = order(f, true).ok_or("entry requires the full runtime")?;
    if plan.borrowed {
        super::direct_core::push_views(out)?;
    }
    emit_items(out, module, [(0, f, plan)])
}

fn emit_items<'a>(
    out: &mut String,
    module: &Module,
    items: impl IntoIterator<Item = (usize, &'a Function, Plan)>,
) -> Result<(), String> {
    for (id, f, plan) in items {
        if plan.borrowed {
            let arity = f.args.len() - 1;
            writeln!(out, "pub const BUFFER_NAME_{id}:&str={:?};", f.name).unwrap();
            writeln!(out, "#[inline] pub fn buffer_{id}(bytes:&[u8],args:&[u64;{arity}],fuel:u64)->Result<u64,&'static str>{{buffer_at_{id}::<0>(bytes,args,fuel)}}").unwrap();
            writeln!(out, "#[inline] pub fn buffer_at_{id}<const POS:usize>(bytes:&[u8],args:&[u64;{arity}],fuel:u64)->Result<u64,&'static str>{{view_positioned::<POS,{}>(bytes,args,fuel,view{id})}}", f.args.len()).unwrap();
            if f.blocks.len() <= 16 && f.blocks.iter().map(Vec::len).sum::<usize>() <= 96 {
                out.push_str("#[inline(always)]\n");
            }
            writeln!(out,"fn view{id}(bytes:&[u8],first:u64,args:&[u64],fuel:&mut u64)->Trap<u64>{{if args.len()!={}{{return Err(\"argument count\")}} let mut r=[0u64;{}];r[0]=first&mask({});",f.args.len()-1,f.regs,f.args[0]).unwrap();
        } else {
            super::entry_header(out, id, f);
            writeln!(
                out,
                "let mut remaining = fuel; dag{id}(args, &mut remaining) }}"
            )
            .unwrap();
            // Bound duplication while exposing arity and fuel to the optimizer.
            if module.functions.len() <= 4
                && !plan.cyclic
                && f.blocks.len() <= 16
                && f.blocks.iter().map(Vec::len).sum::<usize>() <= 96
            {
                out.push_str("#[inline(always)]\n");
            }
            writeln!(out,"fn dag{id}(args:&[u64],fuel:&mut u64)->Trap<u64>{{if args.len()!={}{{return Err(\"argument count\")}} let mut r=[0u64;{}];",f.args.len(),f.regs).unwrap();
        }
        let first = usize::from(plan.borrowed);
        for (i, w) in f.args.iter().enumerate().skip(first) {
            writeln!(out, "r[{i}]=args[{}]&mask({w});", i - first).unwrap();
        }
        if plan.cyclic {
            out.push_str("let mut pc=0usize; loop {\n");
        } else {
            // Each forward target begins immediately after its labeled block.
            for b in plan.blocks.iter().skip(1).rev() {
                writeln!(out, "'b{b}: {{").unwrap();
            }
        }
        for &b in &plan.blocks {
            let body = &f.blocks[b];
            if plan.cyclic {
                writeln!(out, "if pc=={b}{{").unwrap();
            } else if b != 0 {
                out.push_str("}\n");
            }
            if let Some(repeat) = &plan.loops[b] {
                repeat.emit(out, f, b, &plan)?;
                if plan.cyclic {
                    out.push_str("}\n");
                }
                if out.len() > SOURCE_LIMIT {
                    return Err("generated source size limit".into());
                }
                continue;
            }
            if plan.borrowed && plan.cyclic {
                counted::emit_stream(out, f, b)?;
            }
            writeln!(
                out,
                "*fuel=fuel.checked_sub({}).ok_or(\"out of fuel\")?;",
                body.len()
            )
            .unwrap();
            let consumed = if plan.borrowed {
                counted::emit_window(out, body)
            } else {
                0
            };
            for inst in &body[consumed..] {
                match inst {
                    Inst::Phi(..) => (),
                    Inst::Load(d, w, p) => {
                        writeln!(out, "r[{d}]=view_load(bytes,{}, {w})?;", expr(*p)).unwrap()
                    }
                    Inst::Gep(d, p, stride, w, i) => writeln!(
                        out,
                        "r[{d}]=gep({}, {stride}, {w}, {})?;",
                        expr(*p),
                        expr(*i)
                    )
                    .unwrap(),
                    Inst::Br(t) => edge(out, f, b, *t, &plan)?,
                    Inst::Cond(v, t, u) => {
                        writeln!(out, "if {}!=0{{", expr(*v)).unwrap();
                        edge(out, f, b, *t, &plan)?;
                        out.push_str("}else{\n");
                        edge(out, f, b, *u, &plan)?;
                        out.push_str("}\n");
                    }
                    Inst::Ret(v) => writeln!(
                        out,
                        "return Ok({}&mask({}));",
                        v.map(expr).unwrap_or("0u64".into()),
                        f.ret
                    )
                    .unwrap(),
                    _ => scalar(out, inst).unwrap(),
                }
            }
            if plan.cyclic {
                out.push_str("}\n");
            }
            if out.len() > SOURCE_LIMIT {
                return Err("generated source size limit".into());
            }
        }
        if plan.cyclic {
            out.push_str("return Err(\"invalid block\")} }\n");
        } else {
            out.push_str("}\n");
        }
    }
    Ok(())
}
