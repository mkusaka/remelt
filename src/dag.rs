//! Emit bounded acyclic scalar functions in topological order. A branch
//! assigns the incoming PHIs on its edge before the next guard can run.
use super::{Inst, Module, SOURCE_LIMIT, expr, scalar};
use crate::Function;
use std::fmt::Write;

fn order(f: &Function) -> Option<Vec<usize>> {
    if !(2..=64).contains(&f.blocks.len()) || f.regs > 128 || f.regs < f.args.len() {
        return None;
    }
    let mut edges = vec![Vec::new(); f.blocks.len()];
    let mut incoming = vec![0usize; f.blocks.len()];
    for (b, body) in f.blocks.iter().enumerate() {
        for inst in body {
            match inst {
                Inst::Br(t) => edges[b].push(*t),
                Inst::Cond(_, a, c) => edges[b].extend([*a, *c]),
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
            *incoming.get_mut(t)? += 1;
        }
    }
    if incoming[0] != 0 {
        return None;
    }
    let mut ready = vec![0];
    let mut result = vec![];
    while let Some(b) = ready.pop() {
        result.push(b);
        for &t in &edges[b] {
            incoming[t] -= 1;
            if incoming[t] == 0 {
                ready.push(t)
            }
        }
    }
    (result.len() == f.blocks.len()).then_some(result)
}

fn edge(out: &mut String, f: &Function, b: usize, t: usize) -> Result<(), String> {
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
    writeln!(out, "pc={t};").unwrap();
    Ok(())
}

pub(super) fn emit(out: &mut String, module: &Module) -> Result<bool, String> {
    out.push_str(
        "fn direct(name:&str,args:&[u64],fuel:&mut u64)->Option<Trap<u64>>{match name {\n",
    );
    let mut items = vec![];
    for (id, f) in module.functions.iter().enumerate() {
        if let Some(plan) = order(f) {
            writeln!(out, "{:?}=>Some(dag{id}(args,fuel)),", f.name).unwrap();
            items.push((id, f, plan));
        }
    }
    out.push_str("_=>None,}}\n");
    let complete = !items.is_empty() && items.len() == module.functions.len();
    for (id, f, plan) in items {
        super::entry_header(out, id, f);
        writeln!(
            out,
            "let mut remaining = fuel; dag{id}(args, &mut remaining) }}"
        )
        .unwrap();
        writeln!(out,"fn dag{id}(args:&[u64],fuel:&mut u64)->Trap<u64>{{if args.len()!={}{{return Err(\"argument count\")}} let mut r=[0u64;{}];let mut pc=0usize;",f.args.len(),f.regs).unwrap();
        for (i, w) in f.args.iter().enumerate() {
            writeln!(out, "r[{i}]=args[{i}]&mask({w});").unwrap();
        }
        for b in plan {
            let body = &f.blocks[b];
            writeln!(
                out,
                "if pc=={b}{{*fuel=fuel.checked_sub({}).ok_or(\"out of fuel\")?;",
                body.len()
            )
            .unwrap();
            for inst in body {
                match inst {
                    Inst::Phi(..) => (),
                    Inst::Br(t) => edge(out, f, b, *t)?,
                    Inst::Cond(v, t, u) => {
                        writeln!(out, "if {}!=0{{", expr(*v)).unwrap();
                        edge(out, f, b, *t)?;
                        out.push_str("}else{\n");
                        edge(out, f, b, *u)?;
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
            out.push_str("}\n");
            if out.len() > SOURCE_LIMIT {
                return Err("generated source size limit".into());
            }
        }
        out.push_str("Err(\"invalid block\")}\n");
    }
    Ok(complete)
}
