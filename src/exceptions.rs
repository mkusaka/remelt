// Tags 1 through 15 identify types within a linked module. Zero selects
// cleanup, and 16 selects the trailing catch-all clause.
type ExceptionTypes<'a> = BTreeMap<&'a str, (u8, u8)>;
fn exception_types(input: &str) -> Parsed<ExceptionTypes<'_>> {
    let mut types = BTreeMap::new();
    for name in input.lines().filter_map(|line| {
        let symbol = strip_comment(line)
            .trim()
            .strip_suffix(" = external constant ptr")?;
        symbol.starts_with("@_ZTI").then_some(symbol)
    }) {
        let code = name.strip_prefix("@_ZTI").ok_or("missing exception type")?;
        let (tag, bytes) = match code {
            "i" => (1, 4),
            "j" => (2, 4),
            "b" => (3, 1),
            "c" => (4, 1),
            "a" => (5, 1),
            "h" => (6, 1),
            "s" => (7, 2),
            "t" => (8, 2),
            "l" => (9, 8),
            "m" => (10, 8),
            "x" => (11, 8),
            "y" => (12, 8),
            "f" => (13, 4),
            "d" => (14, 8),
            "PKc" => (15, 8),
            _ => return Err("unsupported exception payload descriptor".into()),
        };
        if types.insert(name, (tag, bytes)).is_some() {
            return Err("duplicate exception payload descriptor".into());
        }
    }
    Ok(types)
}

include!("enum_exceptions.rs");

// Convert the closed scalar portion of the Itanium exception ABI.
// Private opcodes cannot be supplied by source text. Ordinary SSA, pointer,
// call signature and control-flow checks run after normalization.
fn exception_edges(input: &str) -> Parsed<String> {
    use std::fmt::Write;
    let fail = || "unsupported C++ exception layout".to_string();
    let mut types = exception_types(input)?;
    let mut enums = EnumExceptions::parse(input, &mut types)?;
    let linux_x64 = input.lines().any(|line| {
        matches!(
            strip_comment(line).trim(),
            r#"target triple = "x86_64-pc-linux-gnu""#
                | r#"target triple = "x86_64-unknown-linux-gnu""#
        )
    });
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
    let mut first_body_line = false;
    let mut active = None;
    let mut forwarded = BTreeMap::new();
    let mut expected = None;
    let mut rethrowing = None;
    let mut cleanups = BTreeMap::new();
    let mut must_catch = false;
    let mut handlers = BTreeSet::new();
    let mut count = 0;
    while let Some(s) = lines.next() {
        count += 1;
        if s.len() > 65536 || count > MODULE_LINES * 2 || out.len() > 16 * 1024 * 1024 {
            return Err(fail());
        }
        if enums.metadata.contains(s) {
            continue;
        }
        if s.strip_suffix(" = external constant ptr")
            .is_some_and(|name| types.contains_key(name))
        {
            continue;
        }
        // A comdat group has no selection to perform inside a linked module.
        if s.starts_with('$') && s.ends_with(" = comdat any") {
            continue;
        }
        // Clang emits a dead trap at -O0, sometimes preceded by a
        // dead block whose only instruction branches to the trap.
        // Never drop an entry label. Incoming edges to either omitted
        // label will fail ordinary label resolution.
        let entry = first_body_line;
        first_body_line = s.starts_with("define ");
        if personality && !entry && s.ends_with(':') {
            let mut tail = lines.clone();
            if let Some(target) = tail.peek().and_then(|s| s.strip_prefix("br label %"))
                && valid_name(target)
            {
                tail.next();
                if tail.next().and_then(|s| s.strip_suffix(':')) != Some(target) {
                    tail = lines.clone();
                }
            }
            if tail.next() == Some("call void @llvm.trap()") && tail.next() == Some("unreachable") {
                lines = tail;
                continue;
            }
        }
        if s.ends_with(':') || s.starts_with("define ") {
            // A store on only one incoming edge cannot establish a
            // payload layout for an enum throw in another block.
            enums.slots.clear();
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
        if (s == "}" || s.ends_with(':'))
            && (active.is_some() || rethrowing.is_some() || must_catch)
        {
            return Err(fail());
        }
        let (lhs, rhs) = s.split_once(" = ").map_or(("", s), |(l, r)| (l, r));
        // Optimized catches may share an end_catch block, or split
        // after a common begin_catch. Only carry one identical object
        // across forward branches. The CFG check below accounts for
        // every incoming edge, including unrelated ordinary branches.
        if s == "}" && (!forwarded.is_empty() || !cleanups.is_empty() || !handlers.is_empty()) {
            return Err(fail());
        }
        if let Some(label) = s.strip_suffix(':') {
            must_catch = handlers.remove(label);
        }
        if let Some(label) = s.strip_suffix(':')
            && let Some((object, count)) = forwarded.remove(label)
        {
            active = Some(object);
            expected = Some(count);
        } else if !rhs.starts_with("phi ")
            && !rhs.starts_with("landingpad ")
            && let Some(count) = expected.take()
        {
            writeln!(out, "\x01catch.edges {count}").unwrap();
        }
        // A rethrow cleanup can share its end_catch with other
        // cleanups via a forward branch. Check all incoming edges
        // before suppressing the release of the in-flight object.
        if let Some(label) = s.strip_suffix(':')
            && let Some((pad, count)) = cleanups.remove(label)
        {
            if active.is_some()
                || pad
                    != lines
                        .peek()
                        .is_some_and(|s| s.contains(" = landingpad { ptr, i32 }"))
            {
                return Err(fail());
            }
            rethrowing = Some(count);
        }
        if let Some(target) = s.strip_prefix("br label %")
            && let Some(count) = rethrowing.take()
        {
            let (pad, n) = cleanups.entry(target).or_insert((false, 0usize));
            if !valid_name(target) || *pad {
                return Err(fail());
            }
            *n += 1;
            writeln!(out, "\x01catch.edges {count}").unwrap();
        }
        let mut forward = |target, object| -> Parsed<()> {
            let (value, n) = forwarded.entry(target).or_insert((object, 0usize));
            if !valid_name(target) || *value != object {
                return Err(fail());
            }
            *n += 1;
            Ok(())
        };
        if s.starts_with("br ") && (active.is_some() || must_catch) {
            let object = active.take();
            let mut count = 0;
            for suffix in s.split("label %").skip(1) {
                let target = suffix.split(',').next().ok_or_else(fail)?.trim();
                if let Some(value) = object {
                    forward(target, value)?;
                }
                if must_catch {
                    handlers.insert(target);
                }
                count += 1;
            }
            must_catch = false;
            if !(1..=2).contains(&count) {
                return Err(fail());
            }
        }
        if !enums.names.is_empty() {
            enums.observe_store(s);
        }
        let call = rhs.strip_prefix("tail ").unwrap_or(rhs);
        if let Some(rest) = rhs.strip_prefix("invoke ") {
            if !personality || rethrowing.is_some() {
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
            // An invoke inside a catch may throw a second object.
            // Both continuations still owe end_catch for the first one.
            // A direct throw cannot take its normal edge.
            if !invocation.starts_with("void @__cxa_rethrow(")
                && let Some(object) = active.take()
            {
                let (normal, cleanup) = edges.split_once(" unwind label %").ok_or_else(fail)?;
                if !invocation.starts_with("void @__cxa_throw(") {
                    forward(normal, object)?;
                }
                forward(cleanup, object)?;
            }
            if invocation.starts_with("void @__cxa_rethrow(") {
                let object = active.take().ok_or_else(fail)?;
                let (_, target) = edges.split_once(" unwind label %").ok_or_else(fail)?;
                if !lhs.is_empty() || !exception_args(invocation)?.is_empty() || !valid_name(target)
                {
                    return Err(fail());
                }
                let (pad, n) = cleanups.entry(target).or_insert((true, 0usize));
                if !*pad {
                    return Err(fail());
                }
                *n += 1;
                writeln!(out, "\x01invoke \x01throw ptr %{object} to label %{edges}").unwrap();
            } else if invocation.starts_with("void @__cxa_throw(") {
                if !lhs.is_empty() {
                    return Err(fail());
                }
                let (object, tag, bytes) = throw_object(invocation, &mut types, &enums)?;
                writeln!(out, "\x01exception.tag {tag} {bytes} ptr %{object}").unwrap();
                writeln!(out, "\x01invoke \x01throw ptr %{object} to label %{edges}").unwrap();
            } else {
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
            let cleanup = clause == "cleanup";
            let mut next = (!cleanup).then_some(clause);
            let mut mask = 0u16;
            let mut fallback = if cleanup { 0 } else { u8::MAX };
            loop {
                let current = next
                    .take()
                    .or_else(|| lines.next_if(|s| s.starts_with("catch ")));
                let Some(current) = current else {
                    break;
                };
                let name = current.strip_prefix("catch ptr ").ok_or_else(fail)?;
                if fallback == 16 {
                    return Err(fail());
                }
                if name == "null" {
                    fallback = 16;
                } else {
                    let &(tag, _) = types.get(name).ok_or_else(fail)?;
                    let bit = 1u16 << tag;
                    if mask & bit != 0 {
                        return Err(fail());
                    }
                    mask |= bit;
                }
            }
            if rethrowing.is_some() || active.is_some() {
                // The previous catch must end even if the next type misses.
                // An exhaustive handler replaces cleanup only when all
                // forward branches reach another begin_catch.
                if fallback == 16 {
                    must_catch = true;
                } else if !cleanup {
                    return Err(fail());
                }
            }
            writeln!(out, "{lhs} = \x01landing {mask} {fallback}").unwrap();
        } else if let Some(pad) = s.strip_prefix("resume { ptr, i32 } ") {
            if !personality || active.is_some() {
                return Err(fail());
            }
            writeln!(out, "\x01resume {pad}").unwrap();
        } else if call.starts_with("call ptr @__cxa_allocate_exception(") {
            let allocation = exception_args(call)?;
            let bytes = allocation
                .strip_prefix("i64 ")
                .ok_or_else(fail)?
                .parse::<u8>()
                .map_err(|_| fail())?;
            if !matches!(bytes, 1 | 2 | 4 | 8)
                || !types.values().any(|&(_, n)| n == bytes || n == 0)
                || lhs.is_empty()
            {
                return Err(fail());
            }
            if !enums.names.is_empty() {
                let object = lhs.strip_prefix('%').ok_or_else(fail)?;
                if enums.slots.insert(object, (bytes, false)).is_some() {
                    return Err(fail());
                }
            }
            writeln!(out, "{lhs} = call ptr @malloc({allocation})").unwrap();
        } else if call.starts_with("call void @__cxa_throw(") {
            let (object, tag, bytes) = throw_object(call, &mut types, &enums)?;
            writeln!(out, "\x01exception.tag {tag} {bytes} ptr %{object}").unwrap();
            if lines.next() != Some("unreachable") || active.is_some() || !lhs.is_empty() {
                return Err(fail());
            }
            writeln!(out, "\x01raise ptr %{object}").unwrap();
        } else if call.starts_with("call i32 @llvm.eh.typeid.for.p0(") {
            let mut arg = Cursor(exception_args(call)?);
            arg.expect("ptr")?;
            arg.attributes()?;
            let name = arg.next()?;
            let tag = if name == "null" {
                16
            } else {
                types.get(name).ok_or_else(fail)?.0
            };
            arg.end()?;
            writeln!(out, "{lhs} = add i32 0, {tag}").unwrap();
        } else if call.starts_with("call ptr @__cxa_begin_catch(") {
            let mut arg = Cursor(exception_args(call)?);
            let object = exception_argument(&mut arg)?;
            arg.end()?;
            if !personality
                || rethrowing.is_some()
                || active.replace(object).is_some()
                || lhs.is_empty()
            {
                return Err(fail());
            }
            must_catch = false;
            if types.contains_key("@_ZTIPKc") {
                // A by-value const char* catch receives the stored guest
                // pointer. Rethrow and end_catch still use the enclosing
                // exception object, including when its payload is null.
                writeln!(out, "{lhs} = \x01exception.value ptr %{object}").unwrap();
                // Clang on Linux x64 binds a pointer reference through
                // the original unwind header, not the adjusted result.
                // The guest object already names the first payload byte.
                if let Some((dest, source)) = lines.peek().and_then(|s| s.split_once(" = "))
                    && let Some((base, offset)) = source
                        .strip_prefix("getelementptr i8, ptr %")
                        .and_then(|s| s.split_once(", "))
                    && base == object
                {
                    if !linux_x64 || !matches!(offset, "i32 32" | "i64 32") {
                        return Err(fail());
                    }
                    writeln!(out, "{dest} = getelementptr i8, ptr %{object}, i64 0").unwrap();
                    lines.next();
                }
            } else {
                writeln!(out, "{lhs} = getelementptr i8, ptr %{object}, i64 0").unwrap();
            }
        } else if call.starts_with("call void @__cxa_end_catch(") {
            if !exception_args(call)?.is_empty() || !lhs.is_empty() {
                return Err(fail());
            }
            if let Some(count) = rethrowing.take() {
                writeln!(out, "\x01catch.edges {count}").unwrap();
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

fn throw_object<'a>(
    call: &'a str,
    types: &mut ExceptionTypes<'_>,
    enums: &EnumExceptions<'_>,
) -> Parsed<(&'a str, u8, u8)> {
    let mut args = Cursor(exception_args(call)?);
    let object = exception_argument(&mut args)?;
    args.expect(",")?;
    args.expect("ptr")?;
    args.attributes()?;
    let name = args.next()?;
    let (tag, bytes) = types.get_mut(name).ok_or("unknown exception descriptor")?;
    if enums.names.contains(name) {
        let Some(&(size, true)) = enums.slots.get(object) else {
            return Err("missing enum payload store".into());
        };
        if *bytes != 0 && *bytes != size {
            return Err("inconsistent enum payload size".into());
        }
        *bytes = size;
    }
    args.expect(",")?;
    args.expect("ptr")?;
    args.expect("null")?;
    args.end()?;
    Ok((object, *tag, *bytes))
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
            if let Some(lines) = self.body.blocks.get(id) {
                for (_, line) in lines {
                    if let Some(expected) = line.strip_prefix("\x01catch.edges ")
                        && expected.parse::<usize>().ok() != Some(preds[id].len())
                    {
                        return Err("inconsistent catch lifetime".into());
                    }
                }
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
                        .any(|i| matches!(i, Inst::Landing(..))))
            {
                return Err("invalid catchpad predecessor".into());
            }
            let pad = block.iter().position(|i| matches!(i, Inst::Landing(..)));
            if let Some(pos) = pad
                && (id == 0
                    || block[..pos].iter().any(|i| !matches!(i, Inst::Phi(..)))
                    || block[pos + 1..]
                        .iter()
                        .any(|i| matches!(i, Inst::Landing(..))))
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
