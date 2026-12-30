// Preserve the record convention independently of the opaque pointer type.
// A byval argument is a distinct guest allocation in the callee's frame.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RecordPassing<'a> {
    ByValue(&'a str),
    ReturnSlot(&'a str),
}

impl<'a> Cursor<'a> {
    fn record_passing(&mut self, ty: Ty) -> Parsed<Option<RecordPassing<'a>>> {
        self.attributes()?;
        let by_value = self.take("byval");
        if !by_value && !self.take("sret") {
            return Ok(None);
        }
        if ty != Ty::Ptr {
            return Err("record parameter requires a default-space pointer".into());
        }
        self.expect("(")?;
        let name = self.record_name()?;
        self.expect(")")?;
        self.attributes()?;
        Ok(Some(if by_value {
            RecordPassing::ByValue(name)
        } else {
            RecordPassing::ReturnSlot(name)
        }))
    }
}

impl Decoder<'_, '_> {
    fn record_prologue(&mut self) -> Parsed<Vec<Inst>> {
        let mut entry = Vec::new();
        let sig = &self.body.sig;
        for (i, passing) in sig.passing.iter().enumerate() {
            let Some(attr) = passing else { continue };
            // A byval copy is private to the callee under either convention.
            // Explicit return slots still require the public C convention.
            if !self.sysv
                || sig.variadic
                || (sig.fast && matches!(attr, RecordPassing::ReturnSlot(_)))
            {
                return Err("record parameters require a fixed x86-64 Linux C function".into());
            }
            let (RecordPassing::ByValue(name) | RecordPassing::ReturnSlot(name)) = attr;
            let record = self
                .types
                .get(name)
                .ok_or("unknown record parameter type")?;
            if record.size == 0 || record.fields.is_empty() {
                return Err("empty record parameter".into());
            }
            if matches!(attr, RecordPassing::ReturnSlot(_)) {
                if i != 0 || sig.ret != Ty::Void {
                    return Err("expected leading sret pointer and void return".into());
                }
                continue;
            }
            let bytes = record.size;
            let copy = self.temp_reg()?;
            self.byval.insert(i, copy);
            entry.push(Inst::Alloca(copy, bytes));
            entry.push(Inst::Copy(
                Val::Reg(copy),
                Val::Reg(i),
                Val::Imm(bytes as u64),
                false,
            ));
        }
        *self.expansion_budget = self
            .expansion_budget
            .checked_sub(entry.len())
            .ok_or("scalar expansion budget exceeded")?;
        Ok(entry)
    }
}

fn global_record(
    c: &mut Cursor<'_>,
    record: &Storage,
    budget: usize,
    env: &GlobalInit<'_, '_>,
) -> Parsed<Vec<u8>> {
    if record.size > budget {
        return Err("global byte budget exceeded".into());
    }
    if c.take("zeroinitializer") {
        return Ok(vec![0; record.size]);
    }
    let mut data = Vec::new();
    if record.packed {
        c.expect("<")?;
    }
    c.expect("{")?;
    for (i, (offset, field)) in record.fields.iter().enumerate() {
        if i != 0 {
            c.expect(",")?;
        }
        if *offset < data.len() || *offset > record.size {
            return Err("global record field offset mismatch".into());
        }
        data.resize(*offset, 0);
        if let Member::Named(name) = field {
            if c.record_name()? != name {
                return Err("global nested record type mismatch".into());
            }
            let nested = env
                .types
                .get(name.as_str())
                .ok_or("unknown nested global record")?;
            data.extend(global_record(c, nested, record.size - *offset, env)?);
            continue;
        }
        if let Member::Fixed(bytes, count, ty) = field {
            let mut header = *c;
            header.expect("[")?;
            if header.next()?.parse::<usize>() != Ok(*count) {
                return Err("global array field length mismatch".into());
            }
            header.expect("x")?;
            if header.ty()? != *ty {
                return Err("global array field type mismatch".into());
            }
            header.expect("]")?;
            let size = gep_array_span(*count, *bytes)?;
            let field_data = constant_array(c, size, env)?;
            if field_data.len() != size {
                return Err("global array field size mismatch".into());
            }
            data.extend(field_data);
            continue;
        }
        let Member::Scalar(ty) = field else {
            return Err("expected scalar global record field".into());
        };
        if c.ty()? != *ty {
            return Err("global record field type or offset mismatch".into());
        }
        let bits = match *ty {
            Ty::Ptr => env.pointer(c)?,
            Ty::Int(w @ (8 | 16 | 32 | 64)) => int_literal(c.next()?, w)?,
            Ty::Float(w) => {
                let Val::Imm(bits) = float_constant(c.next()?, w)? else {
                    return Err("invalid floating field".into());
                };
                bits
            }
            _ => return Err("expected numeric global record field".into()),
        };
        data.extend_from_slice(&bits.to_le_bytes()[..ty.bytes()?]);
    }
    c.expect("}")?;
    if record.packed {
        c.expect(">")?;
    }
    if data.is_empty() || data.len() > record.size {
        return Err("empty or oversized global record".into());
    }
    data.resize(record.size, 0);
    Ok(data)
}

// The array stride includes the target's tail padding. Check the complete
// decoded size before allocating storage or expanding a zero initializer.
fn global_record_array(
    c: &mut Cursor<'_>,
    count: usize,
    budget: usize,
    env: &GlobalInit<'_, '_>,
) -> Parsed<Vec<u8>> {
    let literal;
    let (name, record) = if c.peek() == Some("{") {
        literal = c.storage(env.layout, env.types)?;
        (None, &literal)
    } else {
        let name = c.record_name()?;
        (
            Some(name),
            env.types.get(name).ok_or("unknown global record type")?,
        )
    };
    c.expect("]")?;
    if count == 0 || record.size == 0 {
        return Err("empty array of records".into());
    }
    let size = count
        .checked_mul(record.size)
        .filter(|n| *n <= budget)
        .ok_or("global byte budget exceeded")?;
    if c.take("zeroinitializer") {
        return Ok(vec![0; size]);
    }
    c.expect("[")?;
    let mut data = Vec::with_capacity(size);
    for i in 0..count {
        if i != 0 {
            c.expect(",")?;
        }
        // Named records use identity. Literal records must match every
        // field type and offset, including any fixed array lengths.
        let same = match name {
            Some(name) => c.record_name()? == name,
            None => {
                c.peek() == Some("{") && c.storage(env.layout, env.types)?.fields == record.fields
            }
        };
        if !same {
            return Err("global record element type mismatch".into());
        }
        if c.take("zeroinitializer") {
            data.resize(data.len() + record.size, 0);
        } else {
            data.extend(global_record(c, record, record.size, env)?);
        }
    }
    c.expect("]")?;
    Ok(data)
}
