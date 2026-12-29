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
        static ref NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);
    }
    include!("../../../src/driver/abi_handle.rs");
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
        assert_eq!(remelt_bridge_size_export(id), 1);
        assert_eq!(remelt_bridge_store_export(id, 0, 1, 0xff), 0);
        let word = remelt_bridge_load_export(id, 0, 1);
        assert_eq!((word.status, word.value), (0, 0xff));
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
            NEXT_HANDLE.store(u64::MAX - 1, Ordering::Relaxed);
            let a = thread::spawn(|| worker(false));
            let b = thread::spawn(|| worker(true));
            let mut ids = [a.join().unwrap(), b.join().unwrap()];
            ids.sort();
            assert_eq!(ids, [0, u64::MAX - 1]);
            assert_eq!(NEXT_HANDLE.load(Ordering::Relaxed), u64::MAX);
            assert_eq!(remelt_bridge_new_export(1), 0);
        });
    }

    // The guest internals are sequential. Model their ownership and lifetime
    // with a tracked counter while exercising the real host handle protocol.
    struct Instance(loom::alloc::Track<u64>);

    impl Instance {
        fn new() -> Self {
            Self(loom::alloc::Track::new(0))
        }
        fn run(&mut self, _: &str, _: &[u64], _: u64) -> Result<u64, String> {
            *self.0.get_mut() += 1;
            Ok(*self.0.get_ref())
        }
    }

    mod sessions {
        use loom::thread_local;
        include!("../../../src/driver/abi_session.rs");
    }

    #[test]
    fn session_and_buffer_handles_never_alias() {
        loom::model(|| {
            let worker = thread::spawn(|| {
                let id = sessions::remelt_bridge_open_session();
                assert_ne!(id, 0);
                assert_eq!(sessions::remelt_bridge_open_session(), 0);
                assert_eq!(sessions::run(id, "", &[], 0), Ok(1));
                assert_eq!(sessions::run(id, "", &[], 0), Ok(2));
                assert_eq!(remelt_bridge_free_export(id), 2);
                id // Thread exit drops the still-open session.
            });
            let buffer = remelt_bridge_new_export(2);
            let id = sessions::remelt_bridge_open_session();
            let other = worker.join().unwrap();
            let mut ids = [id, other, buffer];
            ids.sort();
            assert_eq!(ids, [1, 2, 3]);
            assert!(sessions::run(other, "", &[], 0).is_err());
            assert!(sessions::run(buffer, "", &[], 0).is_err());
            assert_eq!(sessions::remelt_bridge_close_session(other), 2);
            assert_eq!(sessions::remelt_bridge_close_session(buffer), 2);
            assert_eq!(sessions::run(id, "", &[], 0), Ok(1));
            assert_eq!(sessions::remelt_bridge_close_session(id), 0);
            assert_eq!(sessions::remelt_bridge_close_session(id), 2);
            assert_eq!(sessions::remelt_bridge_open_session(), 4);
            assert!(sessions::run(id, "", &[], 0).is_err());
            assert_eq!(remelt_bridge_free_export(buffer), 0);
        });
    }
}
