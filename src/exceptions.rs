// A single type per linked module lets a typed catch and a catch-all
// use the same selector. No target runtime RTTI or host objects are needed.
fn exception_type(input: &str) -> Parsed<(&str, &'static str)> {
    let mut declared = input.lines().filter_map(|line| {
        let symbol = strip_comment(line)
            .trim()
            .strip_suffix(" = external constant ptr")?;
        symbol.starts_with("@_ZTI").then_some(symbol)
    });
    // The MSVC normalizer uses an internal int throw and validates its
    // own descriptor before reaching this pass.
    let name = declared.next().unwrap_or("@_ZTIi");
    if declared.next().is_some() {
        return Err("multiple exception payload descriptors".into());
    }
    let allocation = match name {
        "@_ZTIb" | "@_ZTIc" | "@_ZTIa" | "@_ZTIh" => "i64 1",
        "@_ZTIs" | "@_ZTIt" => "i64 2",
        "@_ZTIi" | "@_ZTIj" | "@_ZTIf" => "i64 4",
        "@_ZTIl" | "@_ZTIm" | "@_ZTIx" | "@_ZTIy" | "@_ZTId" => "i64 8",
        _ => return Err("unsupported exception payload descriptor".into()),
    };
    Ok((name, allocation))
}

// Convert the closed scalar portion of the Itanium exception ABI.
// Private opcodes cannot be supplied by source text. Ordinary SSA, pointer,
// call signature and control-flow checks run after normalization.
fn exception_edges(input: &str) -> Parsed<String> {
    use std::fmt::Write;
    let fail = || "unsupported C++ exception layout".to_string();
    let (descriptor, allocation) = exception_type(input)?;
    let mut out = String::with_capacity(input.len());
    let mut lines = input
        .lines()
        .map(|s| {
            let clean = strip_comment(s).trim();
            if clean.contains('"') {
                clean
            } else {
                clean.split(", !").next().unwrap_or_default().trim()
            }
        })
        .filter(|s| !s.is_empty())
        .peekable();
    let mut personality = false;
    let mut active = None;
    let mut rethrowing = false;
    let mut count = 0;
    while let Some(s) = lines.next() {
        count += 1;
        if s.len() > 65536 || count > MODULE_LINES * 2 || out.len() > 16 * 1024 * 1024 {
            return Err(fail());
        }
        if s.strip_suffix(" = external constant ptr") == Some(descriptor) {
            continue;
        }
        // A comdat group has no selection to perform inside a linked module.
        if s.starts_with('$') && s.ends_with(" = comdat any") {
            continue;
        }
        // Clang emits a dead trap block at -O0. Any incoming edge to
        // this label is rejected during ordinary label resolution.
        if personality && s.ends_with(':') && lines.peek() == Some(&"call void @llvm.trap()") {
            lines.next();
            if lines.next() != Some("unreachable") {
                return Err(fail());
            }
            continue;
        }
        if s.starts_with("define ") {
            let sig = header(s)?;
            if sig.name.starts_with("__cxa_")
                || matches!(
                    sig.name,
                    "malloc"
                        | "free"
                        | "__CxxFrameHandler3"
                        | "__gxx_personality_v0"
                        | "__gcc_personality_v0"
                        | "llvm.eh.typeid.for.p0"
                )
            {
                return Err(fail());
            }
            personality = s.ends_with("personality ptr @__gxx_personality_v0 {")
                || s.ends_with("personality ptr @__CxxFrameHandler3 {")
                || s.ends_with("personality ptr @__gcc_personality_v0 {");
        }
        if (s == "}" || s.ends_with(':')) && (active.is_some() || rethrowing) {
            return Err(fail());
        }
        let (lhs, rhs) = s.split_once(" = ").map_or(("", s), |(l, r)| (l, r));
        let call = rhs.strip_prefix("tail ").unwrap_or(rhs);
        if let Some(rest) = rhs.strip_prefix("invoke ") {
            if !personality || rethrowing {
                return Err(fail());
            }
            let (invocation, edges) = if let Some((a, b)) = rest.split_once(" to label %") {
                (a, b)
            } else {
                (
                    rest,
                    lines
                        .next()
                        .and_then(|s| s.strip_prefix("to label %"))
                        .ok_or_else(fail)?,
                )
            };
            if invocation.starts_with("void @__cxa_rethrow(") {
                let object = active.take().ok_or_else(fail)?;
                let (_, target) = edges.split_once(" unwind label %").ok_or_else(fail)?;
                if !lhs.is_empty()
                    || !exception_args(invocation)?.is_empty()
                    || lines.next().and_then(|s| s.strip_suffix(':')) != Some(target)
                    || !lines
                        .peek()
                        .is_some_and(|s| s.contains(" = landingpad { ptr, i32 }"))
                {
                    return Err(fail());
                }
                // Clang calls end_catch in a private cleanup. This ends
                // the current catch but the object survives until the
                // next handler finishes handling the same exception.
                rethrowing = true;
                writeln!(
                    out,
                    "\x01invoke \x01throw ptr %{object} to label %{edges}\n{target}:"
                )
                .unwrap();
            } else if invocation.starts_with("void @__cxa_throw(") {
                if !lhs.is_empty() || active.is_some() {
                    return Err(fail());
                }
                let object = throw_object(invocation, descriptor)?;
                writeln!(out, "\x01invoke \x01throw ptr %{object} to label %{edges}").unwrap();
            } else {
                if active.is_some() {
                    return Err(fail());
                }
                out.push_str(&s[..s.len() - rhs.len()]);
                writeln!(out, "\x01invoke {invocation} to label %{edges}").unwrap();
            }
        } else if let Some(rest) = rhs.strip_prefix("landingpad { ptr, i32 }") {
            if !personality || lhs.is_empty() {
                return Err(fail());
            }
            let clause = if rest.is_empty() {
                lines.next().ok_or_else(fail)?
            } else {
                rest.trim()
            };
            let clause =
                if clause == "cleanup" && lines.peek().is_some_and(|s| s.starts_with("catch ")) {
                    lines.next().ok_or_else(fail)?
                } else {
                    clause
                };
            if rethrowing && clause != "cleanup" {
                return Err(fail());
            }
            let selector = match clause {
                "cleanup" => 0,
                "catch ptr null" => 1,
                typed if typed.strip_prefix("catch ptr ") == Some(descriptor) => 1,
                _ => return Err(fail()),
            };
            writeln!(out, "{lhs} = \x01landing {selector}").unwrap();
        } else if let Some(pad) = s.strip_prefix("resume { ptr, i32 } ") {
            if !personality || active.is_some() {
                return Err(fail());
            }
            writeln!(out, "\x01resume {pad}").unwrap();
        } else if call.starts_with("call ptr @__cxa_allocate_exception(") {
            if exception_args(call)? != allocation || lhs.is_empty() {
                return Err(fail());
            }
            writeln!(out, "{lhs} = call ptr @malloc({allocation})").unwrap();
        } else if call.starts_with("call void @__cxa_throw(") {
            let object = throw_object(call, descriptor)?;
            if lines.next() != Some("unreachable") || active.is_some() || !lhs.is_empty() {
                return Err(fail());
            }
            writeln!(out, "\x01raise ptr %{object}").unwrap();
        } else if call.starts_with("call i32 @llvm.eh.typeid.for.p0(") {
            let mut arg = Cursor(exception_args(call)?);
            arg.expect("ptr")?;
            arg.attributes()?;
            arg.expect(descriptor)?;
            arg.end()?;
            writeln!(out, "{lhs} = add i32 0, 1").unwrap();
        } else if call.starts_with("call ptr @__cxa_begin_catch(") {
            let mut arg = Cursor(exception_args(call)?);
            let object = exception_argument(&mut arg)?;
            arg.end()?;
            if !personality || rethrowing || active.replace(object).is_some() || lhs.is_empty() {
                return Err(fail());
            }
            writeln!(out, "{lhs} = getelementptr i8, ptr %{object}, i64 0").unwrap();
        } else if call.starts_with("call void @__cxa_end_catch(") {
            if !exception_args(call)?.is_empty() || !lhs.is_empty() {
                return Err(fail());
            }
            if rethrowing {
                rethrowing = false;
                writeln!(out, "\x01end.rethrow").unwrap();
            } else {
                let obj = active.take().ok_or_else(fail)?;
                writeln!(out, "call void @free(ptr %{obj})").unwrap();
            }
        } else {
            writeln!(out, "{s}").unwrap();
        }
    }
    Ok(out)
}

fn throw_object<'a>(call: &'a str, descriptor: &str) -> Parsed<&'a str> {
    let mut args = Cursor(exception_args(call)?);
    let object = exception_argument(&mut args)?;
    args.expect(",")?;
    args.expect("ptr")?;
    args.attributes()?;
    args.expect(descriptor)?;
    args.expect(",")?;
    args.expect("ptr")?;
    args.expect("null")?;
    args.end()?;
    Ok(object)
}

fn exception_args(call: &str) -> Parsed<&str> {
    let (_, tail) = call.split_once('(').ok_or("missing ABI arguments")?;
    let (args, attrs) = tail.rsplit_once(')').ok_or("invalid ABI arguments")?;
    let mut c = Cursor(attrs);
    if attrs.trim_start().starts_with('#') {
        c.name('#')?
            .parse::<u32>()
            .map_err(|_| "invalid exception attribute group")?;
    }
    c.end()?;
    Ok(args)
}

fn exception_argument<'a>(c: &mut Cursor<'a>) -> Parsed<&'a str> {
    c.expect("ptr")?;
    c.attributes()?;
    c.name('%')
}

impl Decoder<'_, '_> {
    fn invoke(&mut self, line: &str) -> Parsed<Inst> {
        let (head, tail) = line
            .split_once(" to label %")
            .ok_or("missing invoke destination")?;
        let (next, pad) = tail
            .split_once(" unwind label %")
            .ok_or("missing unwind label")?;
        let block = |label: &str| {
            self.body
                .labels
                .get(label)
                .copied()
                .ok_or("unknown invoke label")
        };
        let (normal, unwind) = (block(next)?, block(pad)?);
        if normal == unwind {
            return Err("duplicate invoke target".into());
        }
        if let Some(ptr) = head.strip_prefix("\x01invoke \x01throw ") {
            let mut c = Cursor(ptr);
            let object = self.pointer(&mut c)?;
            c.end()?;
            return Ok(Inst::RaiseTo(object, normal, unwind));
        }
        let call = self.inst(&head.replacen("\x01invoke", "call", 1))?;
        let (dst, target, values) = match call {
            Inst::Call(dst, id, values) => (dst, InvokeTarget::Local(id), values),
            Inst::Indirect(dst, ptr, targets, values) => {
                (dst, InvokeTarget::Callback(ptr, targets), values)
            }
            _ => return Err("expected local call or callback".into()),
        };
        Ok(Inst::Invoke(dst, target, values, normal, unwind))
    }

    fn validate_handlers(
        &mut self,
        blocks: &[Vec<Inst>],
        edges: &mut Vec<Vec<usize>>,
        preds: &mut Vec<Vec<usize>>,
    ) -> Parsed<()> {
        let mut split = BTreeMap::new();
        for (id, block) in blocks.iter().enumerate() {
            if let Some(lines) = self.body.blocks.get(id)
                && lines.iter().any(|(_, s)| *s == "\x01end.rethrow")
                && (preds[id].len() != 1
                    || !matches!(blocks[preds[id][0]].last(), Some(Inst::RaiseTo(_,_,dest)) if *dest == id))
            {
                return Err("shared rethrow cleanup".into());
            }
            // A catchpad may only be reached by its own catchswitch.
            // The normalized graph contains a plain branch here, so
            // check the original marker before forgetting the token.
            if let Some(lines) = self.body.blocks.get(id)
                && let Some(pos) = lines
                    .iter()
                    .position(|(_, s)| s.ends_with(" = \x01catchpad"))
                && (pos != 0
                    || preds[id].len() != 1
                    || !matches!(blocks[preds[id][0]].last(), Some(Inst::Br(dest)) if *dest == id)
                    || !blocks[preds[id][0]]
                        .iter()
                        .any(|i| matches!(i, Inst::Landing(_))))
            {
                return Err("invalid catchpad predecessor".into());
            }
            let pad = block.iter().position(|i| matches!(i, Inst::Landing(_)));
            if let Some(pos) = pad
                && (id == 0
                    || block[..pos].iter().any(|i| !matches!(i, Inst::Phi(..)))
                    || block[pos + 1..]
                        .iter()
                        .any(|i| matches!(i, Inst::Landing(_))))
            {
                return Err("misplaced landingpad".into());
            }
            for &source in &preds[id] {
                let unwind = matches!(blocks[source].last(), Some(Inst::Invoke(_,_,_,_,dest) | Inst::RaiseTo(_,_,dest)) if *dest==id);
                if unwind != pad.is_some() {
                    return Err("invalid landingpad predecessor".into());
                }
            }
        }
        // Invoke results are defined on the normal edge. Add a virtual
        // dominator node there, without changing the executable graph.
        for (id, block) in blocks.iter().enumerate() {
            if let Some(Inst::Invoke(Some(dst), _, _, normal, _)) = block.last() {
                let node = edges.len();
                split.insert((id, *normal), node);
                edges[id][0] = node;
                edges.push(vec![*normal]);
                preds.push(vec![id]);
                let from = preds[*normal]
                    .iter_mut()
                    .find(|b| **b == id)
                    .ok_or("missing invoke edge")?;
                *from = node;
                let def = self.defs[*dst]
                    .as_mut()
                    .ok_or("missing invoke definition")?;
                def.1 = node;
                def.2 = 0;
            }
        }
        for u in &mut self.uses {
            if let Some(to) = u.edge_to
                && let Some(&node) = split.get(&(u.block, to))
            {
                u.block = node;
            }
        }
        Ok(())
    }
}
