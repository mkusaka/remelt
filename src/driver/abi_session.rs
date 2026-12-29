// The guest Instance owns all execution state and irrevocably closes on a trap.
// The token remains releasable even after the instance has closed.
use super::{Instance, remelt_issue};

#[derive(Default)]
pub(super) struct SessionSlot(Option<(u64, Instance)>);

impl SessionSlot {
    pub(super) fn open(&mut self) -> Option<u64> {
        if self.0.is_some() {
            return None;
        }
        let id = remelt_issue()?;
        self.0 = Some((id, Instance::new()));
        Some(id)
    }

    pub(super) fn get(&mut self, id: u64) -> Option<&mut Instance> {
        let (key, instance) = self.0.as_mut()?;
        (*key == id).then_some(instance)
    }

    pub(super) fn close(&mut self, id: u64) -> Option<u32> {
        self.get(id)?;
        self.0 = None;
        Some(0)
    }
}

thread_local! {
    static SESSIONS: std::cell::RefCell<SessionSlot> = std::cell::RefCell::new(SessionSlot(None));
}

fn with_slot<T>(f: impl FnOnce(&mut SessionSlot) -> Option<T>) -> Option<T> {
    SESSIONS
        .try_with(|cell| f(&mut *cell.try_borrow_mut().ok()?))
        .ok()?
}

pub(super) fn run(id: u64, name: &str, args: &[u64], fuel: u64) -> Result<u64, String> {
    with_slot(|slot| Some(slot.get(id)?.run(name, args, fuel)))
        .unwrap_or_else(|| Err("invalid session".into()))
}

pub extern "C" fn remelt_bridge_open_session() -> u64 {
    with_slot(SessionSlot::open).unwrap_or(0)
}

pub extern "C" fn remelt_bridge_close_session(id: u64) -> u32 {
    with_slot(|slot| slot.close(id)).unwrap_or(2)
}
