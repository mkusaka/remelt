#![forbid(unsafe_code)]

#[cfg(test)]
mod tests {
    use loom::{
        sync::atomic::{AtomicU64, Ordering},
        thread, thread_local,
    };

    // Only the atomic initializer and TLS implementation are platform-specific.
    // The slot, compare-exchange loop and C entry points are production code.
    loom::lazy_static! {
        static ref NEXT_BUFFER: AtomicU64 = AtomicU64::new(1);
    }
    include!("../../../src/driver/abi_buffer.rs");

    // Join can return before TLS destructors run. Track vector lifetimes
    // until the whole execution has ended instead of counting at join.
    struct Vec<T>(loom::alloc::Track<std::vec::Vec<T>>);

    impl<T> Vec<T> {
        fn new() -> Self {
            Self(loom::alloc::Track::new(std::vec::Vec::new()))
        }
    }

    impl<T> std::ops::Deref for Vec<T> {
        type Target = std::vec::Vec<T>;

        fn deref(&self) -> &Self::Target {
            self.0.get_ref()
        }
    }

    impl<T> std::ops::DerefMut for Vec<T> {
        fn deref_mut(&mut self) -> &mut Self::Target {
            self.0.get_mut()
        }
    }

    fn worker(release: bool) -> u64 {
        let id = remelt_bridge_new_export(1);
        if id == 0 {
            assert_eq!(remelt_bridge_new_export(0), 0);
            return 0;
        }
        assert_eq!(remelt_bridge_new_export(1), 0);
        assert_eq!(remelt_bridge_write_export(id, 0, 42), 0);
        assert_eq!(remelt_stage(id, |bytes| bytes.first().copied()), Some(42));
        assert_eq!(remelt_bridge_read_export(id, 0), 42);
        assert_eq!(remelt_bridge_free_export(id ^ 1), 2);
        if release {
            assert_eq!(remelt_bridge_free_export(id), 0);
            assert_eq!(remelt_bridge_free_export(id), 2);
        }
        id
    }

    #[test]
    fn concurrent_issue_and_release() {
        loom::model(|| {
            let a = thread::spawn(|| worker(true));
            let b = thread::spawn(|| worker(false));
            let mut ids = [a.join().unwrap(), b.join().unwrap()];
            ids.sort();
            assert_eq!(ids, [1, 2]);
            let next = remelt_bridge_new_export(1);
            assert_eq!(next, 3);
            for old in ids {
                assert_eq!(remelt_bridge_read_export(old, 0), -1);
                assert_eq!(remelt_bridge_write_export(old, 0, 7), 2);
                assert_eq!(remelt_bridge_free_export(old), 2);
            }
            assert_eq!(remelt_bridge_read_export(next, 0), 0);
            assert_eq!(remelt_bridge_free_export(next), 0);
        });
    }

    #[test]
    fn last_handle_has_one_owner_and_never_wraps() {
        loom::model(|| {
            NEXT_BUFFER.store(u64::MAX - 1, Ordering::Relaxed);
            let a = thread::spawn(|| worker(false));
            let b = thread::spawn(|| worker(true));
            let mut ids = [a.join().unwrap(), b.join().unwrap()];
            ids.sort();
            assert_eq!(ids, [0, u64::MAX - 1]);
            assert_eq!(NEXT_BUFFER.load(Ordering::Relaxed), u64::MAX);
            assert_eq!(remelt_bridge_new_export(1), 0);
        });
    }
}
