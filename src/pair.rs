// Flat two-field C results use a private result pointer in the guest ABI.
// Once loaded into registers, both fields survive reuse of the scratch slot.
use super::*;

impl Decoder<'_, '_> {
    fn second_field(&mut self, types: &[Ty], base: Val) -> Parsed<Val> {
        let [a, b] = types else {
            return Err("expected a two-field result".into());
        };
        if !self.sysv
            || !self.layout.natural
            || (!self.layout.i64_natural && types.contains(&Ty::Int(64)))
            || !types
                .iter()
                .all(|t| matches!(t, Ty::Int(8 | 16 | 32 | 64) | Ty::Float(_)))
        {
            return Err("unsupported numeric pair layout".into());
        }
        let offset = a.bytes()?.next_multiple_of(b.bytes()?);
        let addr = self.temp_reg()?;
        self.lowered_prefix
            .push(Inst::Gep(addr, base, 1, 64, Val::Imm(offset as u64)));
        Ok(Val::Reg(addr))
    }

    pub(super) fn load_pair(&mut self, types: &[Ty], base: Val) -> Parsed<Vec<Option<Val>>> {
        let second = self.second_field(types, base)?;
        let mut result = Vec::new();
        for (&ty, addr) in types.iter().zip([base, second]) {
            let dst = self.temp_reg()?;
            self.lowered_prefix.push(Inst::Load(dst, ty.bits(), addr));
            result.push(Some(Val::Reg(dst)));
        }
        Ok(result)
    }

    pub(super) fn write_pair(
        &mut self,
        c: &mut Cursor<'_>,
        types: &[Ty],
        returning: bool,
    ) -> Parsed<Inst> {
        let fields = self.record_operand(c, types)?;
        let base = if returning {
            if self.body.sig.pair.as_ref().map(|p| p.as_slice()) != Some(types) {
                return Err("pair result type mismatch".into());
            }
            Val::Reg(0)
        } else {
            c.expect(",")?;
            let ptr = self.pointer(c)?;
            c.memory_suffix()?;
            ptr
        };
        c.end()?;
        let second = self.second_field(types, base)?;
        for ((&ty, addr), value) in types.iter().zip([base, second]).zip(fields) {
            self.lowered_prefix.push(Inst::Store(
                ty.bits(),
                value.ok_or("poison pair field")?,
                addr,
            ));
        }
        if returning {
            Ok(Inst::Ret(None))
        } else {
            self.lowered_prefix
                .pop()
                .ok_or_else(|| "empty pair store".into())
        }
    }

    pub(super) fn call_pair(
        &mut self,
        c: &mut Cursor<'_>,
        types: &[Ty],
        fast: bool,
    ) -> Parsed<Vec<Option<Val>>> {
        let indirect = if c.0.trim_start().starts_with('%') {
            Some(self.value(c, Ty::Ptr)?)
        } else {
            None
        };
        let direct = if indirect.is_none() {
            Some(c.name('@')?)
        } else {
            None
        };
        let slot = match self.pair_slot {
            Some(reg) => reg,
            None => {
                let reg = self.temp_reg()?;
                self.pair_slot = Some(reg);
                reg
            }
        };
        let mut args = vec![Val::Reg(slot)];
        let mut actual = vec![Ty::Ptr];
        let mut passing = vec![None];
        c.expect("(")?;
        if !c.take(")") {
            loop {
                if args.len() >= 256 {
                    return Err("too many pair arguments".into());
                }
                let ty = c.ty()?;
                actual.push(ty);
                if direct
                    .and_then(|name| self.signatures.get(name))
                    .is_some_and(|(_, sig)| sig.discard_poison(args.len(), c))
                {
                    passing.push(None);
                    args.push(Val::Imm(0));
                } else {
                    passing.push(c.record_passing(ty)?);
                    args.push(self.value(c, ty)?);
                }
                if c.take(")") {
                    break;
                }
                c.expect(",")?;
            }
        }
        if c.0.trim_start().starts_with('#') {
            c.next()?;
        }
        let matches = |sig: &Signature<'_>| {
            sig.pair.as_ref().map(|pair| pair.as_slice()) == Some(types)
                && sig.fast == fast
                && sig.passing == passing
                && sig.args.iter().map(|a| a.1).eq(actual.iter().copied())
        };
        let call = if let Some(callee) = indirect {
            let mut targets = Vec::new();
            for &(id, sig) in self.signatures.values() {
                if matches(sig) {
                    targets.push(id);
                    if targets.len() > 64 {
                        return Err("too many matching pair targets".into());
                    }
                }
            }
            if targets.is_empty() {
                return Err("no matching pair target".into());
            }
            Inst::Indirect(None, callee, targets, args)
        } else {
            let name = direct.ok_or("missing direct pair target")?;
            let &(id, sig) = self.signatures.get(name).ok_or("unresolved pair call")?;
            if !matches(sig) {
                return Err("pair call type mismatch".into());
            }
            Inst::Call(None, id, args)
        };
        self.lowered_prefix.push(call);
        self.load_pair(types, Val::Reg(slot))
    }
}
