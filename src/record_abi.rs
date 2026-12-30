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
        let name = self.name('%')?;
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
            if !self.sysv || sig.variadic || sig.fast {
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

fn global_record(c: &mut Cursor<'_>, record: &Storage, budget: usize) -> Parsed<Vec<u8>> {
    if record.size > budget {
        return Err("global byte budget exceeded".into());
    }
    let mut data = Vec::new();
    c.expect("{")?;
    for (i, (offset, field)) in record.fields.iter().enumerate() {
        if i != 0 {
            c.expect(",")?;
        }
        let Member::Scalar(ty) = field else {
            return Err("expected scalar global record field".into());
        };
        if c.ty()? != *ty || *offset < data.len() || *offset > record.size {
            return Err("global record field type or offset mismatch".into());
        }
        // Choose zero for the target's unspecified interior padding bytes.
        data.resize(*offset, 0);
        let bits = match *ty {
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
    if data.is_empty() || data.len() > record.size {
        return Err("empty or oversized global record".into());
    }
    data.resize(record.size, 0);
    Ok(data)
}
