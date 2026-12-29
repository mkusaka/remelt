// Taking the machine out prevents later observation of partially committed
// state on a trap, without copying guest memory before each call.
struct Session(Option<Machine>);
impl Session {
    fn new() -> Self {
        Self(Some(Machine::new(0)))
    }
    fn call(&mut self, fuel: u64, execute: impl FnOnce(&mut Machine) -> Trap<u64>) -> Trap<u64> {
        let mut machine = self.0.take().ok_or("instance closed")?;
        machine.refuel(fuel);
        let value = execute(&mut machine)?;
        self.0 = Some(machine);
        Ok(value)
    }
}
