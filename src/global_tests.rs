//! Independent high-ID global storage must not disturb frame-local IDs.
use crate::runtime::{Machine, gep};

const FIRST: u64 = 0x8000_0000_0000_0000;
const SECOND: u64 = FIRST + (1 << 32);

#[test]
fn globals_survive_restore_without_changing_buffer_addresses() {
    let mut m = Machine::new(8);
    let buf = m.alloc(4).unwrap();
    m.store(buf, 32, 99).unwrap();
    let mark = m.mark();
    m.install_global(&[0x78, 0x56, 0x34, 0x12]).unwrap();
    let local = m.alloc(8).unwrap();
    m.install_global(&[0xff, 0x42, 0xcc, 0xdd]).unwrap();
    assert_eq!(m.load(FIRST, 32), Ok(0x12345678));
    assert_eq!(m.load(gep(SECOND, 1, 32, 1).unwrap(), 16), Ok(0xcc42));
    assert_eq!(m.load(SECOND, 5), Ok(31));
    m.restore(mark);
    assert_eq!(m.mark(), mark);
    assert_eq!(m.load(buf, 32), Ok(99));
    assert_eq!(m.load(SECOND, 8), Ok(255));
    assert!(m.load(local, 8).is_err());
    assert_eq!(m.alloc(8), Ok(3 << 32));
    assert!(m.load(FIRST + 1, 32).is_err());
    assert!(m.load(SECOND + (1 << 32), 8).is_err());
    assert!(m.load(u64::MAX, 8).is_err());
}

#[test]
fn only_read_access_can_observe_global_bytes() {
    let mut m = Machine::new(100);
    m.install_global(&[1, 2, 3, 4]).unwrap();
    let p = m.alloc(4).unwrap();
    assert_eq!(m.store(FIRST, 8, 0), Err("read-only global"));
    assert_eq!(m.fill(FIRST + 1, 0xff, 2), Err("read-only global"));
    assert!(m.access(FIRST, 4).is_err());
    for mode in [false, true] {
        assert_eq!(m.copy(FIRST, p, 4, mode), Err("read-only global"));
        assert_eq!(m.copy(FIRST, FIRST, 1, mode), Err("read-only global"));
        m.copy(p, FIRST, 4, mode).unwrap();
        assert_eq!(m.load(p, 32), Ok(0x04030201));
        assert!(m.copy(p, FIRST + 1, 4, mode).is_err());
        assert_eq!(m.load(p, 32), Ok(0x04030201));
        m.copy(p + 1, FIRST + 2, 2, mode).unwrap();
        assert_eq!(m.load(p, 32), Ok(0x04040301));
    }
    assert_eq!(m.load(FIRST, 32), Ok(0x04030201));
}

#[test]
fn empty_bulk_operations_skip_checks_and_install_is_atomic_on_fuel_failure() {
    let mut m = Machine::new(1);
    assert_eq!(m.install_global(&[1, 2]), Err("out of fuel"));
    m.install_global(&[42]).unwrap();
    m.install_global(&[]).unwrap();
    assert_eq!(m.load(FIRST, 8), Ok(42));
    assert!(m.load(SECOND, 8).is_err());
    m.copy(FIRST, 0, 0, false).unwrap();
    m.copy(FIRST, u64::MAX, 0, true).unwrap();
    m.fill(FIRST, 42, 0).unwrap();
    assert_eq!(m.charge(1), Err("out of fuel"));
}

#[test]
fn globals_and_stack_share_allocation_and_byte_budgets() {
    let mut m = Machine::new(2);
    m.install_global(&[1]).unwrap();
    m.alloc((1 << 24) - 1).unwrap();
    assert_eq!(m.install_global(&[2]), Err("memory limit"));
    assert_eq!(m.alloc(1), Err("memory limit"));
    m.restore(0);
    m.install_global(&[2]).unwrap();
    assert_eq!(m.load(SECOND, 8), Ok(2));
    for _ in 2..65536 {
        m.alloc(0).unwrap();
    }
    assert_eq!(m.install_global(&[]), Err("memory limit"));
    assert_eq!(m.alloc(0), Err("memory limit"));
}

#[test]
fn writable_globals_survive_calls_and_never_become_heap_objects() {
    let mut m = Machine::new(32);
    let first = 0xc000_0000_0000_0000;
    let second = first + (1 << 32);
    m.install_writable(0, &[1, 2]).unwrap();
    m.install_writable(1, &[4, 5]).unwrap();
    assert_eq!(
        m.install_writable(1, &[0]),
        Err("duplicate writable global")
    );
    assert!(m.install_writable(u32::MAX, &[]).is_err());
    assert_eq!(m.load(first, 16), Ok(513));
    assert_eq!(m.load(second, 8), Ok(4));
    assert!(m.heap_free(first).is_err());
    assert!(m.heap_resize(second, 2).is_err());
    let mark = m.mark();
    let p = m.alloc(2).unwrap();
    assert_eq!(p, 1 << 32);
    m.copy(p, first, 2, false).unwrap();
    m.copy(second, p, 2, false).unwrap();
    m.restore(mark);
    assert_eq!(m.load(second, 16), Ok(513));
    m.store(second, 8, 6).unwrap();
    assert_eq!(m.load(first, 8), Ok(1));
    assert_eq!(m.load(second, 8), Ok(6));
    assert_eq!(m.charge(24), Ok(()));
    assert!(m.charge(1).is_err());
    let mut budget = Machine::new(0);
    assert_eq!(budget.install_writable(0, &[1]), Err("out of fuel"));
    assert!(budget.load(first, 8).is_err());
}

#[test]
fn writable_global_tracks_partial_initialization_after_copy() {
    let mut m = Machine::new(6);
    let base = 0xc000_0000_0000_0000;
    m.install_writable(0, &[1, 2, 3, 4]).unwrap();
    assert_eq!(m.dense_buffer(base, 4), Ok(Some(&[1, 2, 3, 4][..])));
    let p = m.alloc(2).unwrap();
    m.store(p, 8, 9).unwrap();
    m.copy(base + 1, p, 2, false).unwrap();
    m.restore(0);
    assert_eq!(m.dense_buffer(base, 4), Ok(None));
    assert_eq!(m.load(base, 16), Ok(0x0901));
    assert_eq!(m.load(base + 2, 8), Err("uninitialized byte"));
    assert_eq!(m.load(base + 3, 8), Ok(4));
    m.store(base + 2, 8, 7).unwrap();
    assert_eq!(m.load(base, 32), Ok(0x0407_0901));
    assert_eq!(m.charge(1), Err("out of fuel"));
}

#[test]
fn short_initialized_copies_preserve_dense_globals() {
    for n in [1, 2, 3, 4, 7, 8, 9, 16, 65] {
        for hole in [None, Some(0), Some(n / 2), Some(n - 1)] {
            let mut m = Machine::new(68 + n);
            let base = 0xc000_0000_0000_0000;
            m.install_writable(0, &[0xaa; 68]).unwrap();
            let p = m.alloc(n + 2).unwrap();
            for i in 0..n {
                if hole != Some(i) {
                    m.store(p + i + 1, 8, i).unwrap();
                }
            }
            m.copy(base + 2, p + 1, n, false).unwrap();
            assert_eq!(m.charge(1), Err("out of fuel"));
            if matches!(n, 1 | 2 | 4 | 8) && hole.is_none() {
                assert!(m.dense_buffer(base, 68).unwrap().is_some());
            }
            assert_eq!(m.load(base + 1, 8), Ok(0xaa));
            assert_eq!(m.load(base + n + 2, 8), Ok(0xaa));
            for i in 0..n {
                assert_eq!(m.load(base + i + 2, 8), m.load(p + i + 1, 8));
            }
        }
    }
}

#[test]
fn complete_initialized_transfers_keep_the_source_and_destination_independent() {
    let base = 0xc000_0000_0000_0000;
    for n in [8, 9, 64, 255, 256, 257] {
        for hole in [None, Some(0), Some(n / 2), Some(n - 1)] {
            let mut m = Machine::new(259 + n);
            m.install_writable(0, &[0x55; 259]).unwrap();
            let p = m.alloc(n).unwrap();
            for i in 0..n {
                if hole != Some(i) {
                    m.store(p + i, 8, i ^ 0xce).unwrap();
                }
            }
            m.copy(base + 1, p, n, false).unwrap();
            assert_eq!(m.charge(1), Err("out of fuel"));
            let packed = hole.is_none() && (9..=256).contains(&n);
            assert_eq!(m.dense_buffer(p, n as usize).unwrap().is_some(), packed);
            assert_eq!(m.load(base, 8), Ok(0x55));
            assert_eq!(m.load(base + 1 + n, 8), Ok(0x55));
            for i in 0..n {
                let expected = if hole == Some(i) {
                    Err("uninitialized byte")
                } else {
                    Ok((i ^ 0xce) & 255)
                };
                assert_eq!(m.load(base + i + 1, 8), expected);
                assert_eq!(m.load(p + i, 8), expected);
            }
            m.store(p, 8, 11).unwrap();
            m.store(base + 1, 8, 12).unwrap();
            assert_eq!(m.load(p, 8), Ok(11));
            m.restore(0);
            assert!(m.load(p, 8).is_err());
            assert_eq!(m.load(base + 1, 8), Ok(12));
        }
    }
}

#[test]
fn promoted_heap_prefix_survives_resize_with_fresh_tail() {
    let mut m = Machine::new(1000);
    let p = m.heap_alloc(64, true).unwrap();
    m.store(p + 63, 8, 42).unwrap();
    let dst = m.alloc_buffer(&[1; 64]).unwrap();
    m.copy(dst, p, 64, true).unwrap();
    assert!(m.dense_buffer(p, 64).unwrap().is_some());
    let q = m.heap_resize(p, 65).unwrap();
    assert!(m.load(p, 8).is_err());
    assert_eq!(m.load(q + 63, 8), Ok(42));
    assert_eq!(m.load(q + 64, 8), Err("uninitialized byte"));
    m.heap_free(q).unwrap();
    assert_eq!(m.load(dst + 63, 8), Ok(42));
}

#[test]
fn initialized_subrange_does_not_promote_the_source() {
    for offset in [0, 1] {
        let mut m = Machine::new(100);
        let p = m.alloc(10).unwrap();
        m.fill(p, 0xa5, 10).unwrap();
        let q = m.alloc_buffer(&[0; 9]).unwrap();
        m.copy(q, p + offset, 9, false).unwrap();
        assert_eq!(m.dense_buffer(p, 10), Ok(None));
        assert_eq!(m.load(q, 8), Ok(0xa5));
        assert_eq!(m.load(q + 8, 8), Ok(0xa5));
    }
}

#[test]
fn complete_copy_to_tracked_storage_keeps_the_source_tracked() {
    let mut m = Machine::new(18);
    let p = m.alloc(9).unwrap();
    let q = m.alloc(9).unwrap();
    m.fill(p, 0xa5, 9).unwrap();
    m.copy(q, p, 9, false).unwrap();
    assert_eq!(m.dense_buffer(p, 9), Ok(None));
    assert_eq!(m.dense_buffer(q, 9), Ok(None));
    assert_eq!(m.load(q + 8, 8), Ok(0xa5));
    m.store(p + 8, 8, 0).unwrap();
    assert_eq!(m.load(q + 8, 8), Ok(0xa5));
    assert_eq!(m.charge(1), Err("out of fuel"));
}
