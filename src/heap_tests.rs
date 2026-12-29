use crate::runtime::Machine;

const GLOBAL: u64 = 0x8000_0000_0000_0000;
const LIMIT: u64 = 16 * 1024 * 1024;

#[test]
fn heap_outlives_frames_and_compaction_reindexes_both_kinds() {
    let mut m = Machine::new(100);
    let host = m.alloc(4).unwrap();
    let mark = m.mark();
    let a = m.heap_alloc(4, true).unwrap();
    let local = m.alloc(4).unwrap();
    m.store(local, 32, 99).unwrap();
    m.heap_free(a).unwrap(); // The last stack slot moves.
    assert_eq!(m.load(local, 32), Ok(99));
    let b = m.heap_alloc(4, false).unwrap();
    m.copy(b, local, 4, false).unwrap();
    m.restore(mark); // The last heap slot moves.
    assert_eq!(m.load(b, 32), Ok(99));
    assert!(m.load(local, 32).is_err());
    assert!(m.load(a, 8).is_err());
    assert_eq!(m.mark(), mark);
    m.copy(host, b, 4, false).unwrap();
    assert_eq!(m.load(host, 32), Ok(99));
    let c = m.heap_alloc(1, true).unwrap();
    m.heap_free(b).unwrap();
    assert_eq!(m.load(c, 8), Ok(0));
    m.restore(0);
    assert_eq!(m.load(c, 8), Ok(0));
    assert!(m.load(host, 8).is_err());
    m.heap_free(c).unwrap();
}

#[test]
fn heap_resizing_retires_old_ids_and_preserves_initialization() {
    let mut m = Machine::new(100);
    let p = m.heap_resize(0, 4).unwrap();
    m.store(p, 16, 0xcafe).unwrap();
    let q = m.heap_resize(p, 8).unwrap();
    assert_ne!(p, q);
    assert!(m.load(p, 8).is_err());
    assert!(m.heap_free(p).is_err());
    assert_eq!(m.load(q, 16), Ok(0xcafe));
    for i in 2..8 {
        assert_eq!(m.load(q + i, 8), Err("uninitialized byte"));
    }
    let r = m.heap_resize(q, 1).unwrap();
    assert_eq!(m.load(r, 8), Ok(0xfe));
    assert_eq!(m.load(r + 1, 8), Err("out of bounds"));
    let fresh = m.heap_resize(r, 1).unwrap();
    assert_ne!(fresh, r);
    assert_eq!(m.heap_resize(fresh, 0), Ok(0));
    assert!(m.heap_free(fresh).is_err());
    let z = m.heap_alloc(0, false).unwrap();
    assert_ne!(z, 0);
    assert_eq!(m.load(z, 8), Err("out of bounds"));
    m.heap_free(z).unwrap();
    m.heap_free(0).unwrap();
}

#[test]
fn resize_errors_do_not_consume_the_original_allocation() {
    let mut m = Machine::new(8);
    let p = m.heap_alloc(4, true).unwrap();
    assert_eq!(m.load(p, 32), Ok(0));
    m.store(p, 32, 7).unwrap();
    assert_eq!(m.heap_resize(p, LIMIT + 1), Err("memory limit"));
    assert_eq!(m.heap_resize(p, 5), Err("out of fuel"));
    assert_eq!(m.load(p, 32), Ok(7));
    let r = m.heap_resize(p, 4).unwrap();
    assert_eq!(m.load(r, 32), Ok(7));
    assert_eq!(m.heap_alloc(1, false), Err("out of fuel"));
    m.heap_free(r).unwrap();
}

#[test]
fn heap_rejects_foreign_and_interior_pointers() {
    let mut m = Machine::new(100);
    m.install_global(&[1, 2, 3, 4]).unwrap();
    let stack = m.alloc(4).unwrap();
    let p = m.heap_alloc(4, false).unwrap();
    for bad in [p + 1, p + 4, stack, GLOBAL, 1, u64::MAX] {
        assert!(m.heap_free(bad).is_err());
        assert!(m.heap_resize(bad, 1).is_err());
        assert!(m.heap_resize(bad, 0).is_err());
    }
    m.copy(p, GLOBAL, 4, false).unwrap();
    assert_eq!(m.load(p, 32), Ok(0x04030201));
    assert!(m.copy(GLOBAL, p, 4, true).is_err());
    assert!(m.copy(p + 1, p, 3, false).is_err());
    m.copy(p + 1, p, 3, true).unwrap();
    assert_eq!(m.load(p, 32), Ok(0x03020101));
    let q = m.heap_alloc(4, true).unwrap();
    m.copy(q, p, 4, false).unwrap();
    m.fill(q + 1, 0xff, 2).unwrap();
    m.copy(p, q, 4, false).unwrap();
    assert_eq!(m.load(p, 32), Ok(0x03ffff01));
    m.heap_free(p).unwrap();
    assert!(m.copy(stack, p, 1, false).is_err());
    assert!(m.store(p, 8, 0).is_err());
    m.heap_free(q).unwrap();
}

#[test]
fn byte_and_slot_limits_include_heap_and_resize_deltas() {
    let mut m = Machine::new(100);
    let p = m.heap_alloc(4, true).unwrap();
    m.alloc(LIMIT - 8).unwrap();
    assert_eq!(m.heap_resize(p, 9), Err("memory limit"));
    let q = m.heap_resize(p, 8).unwrap();
    assert_eq!(m.alloc(1), Err("memory limit"));
    let r = m.heap_resize(q, 4).unwrap();
    m.heap_alloc(4, false).unwrap();
    m.heap_free(r).unwrap();
    m.alloc(4).unwrap();
    assert_eq!(m.heap_alloc(1, true), Err("memory limit"));
    m.restore(0);
    for _ in 1..65536 {
        m.alloc(0).unwrap();
    }
    assert_eq!(m.heap_alloc(0, false), Err("memory limit"));
}

#[test]
fn writable_globals_count_toward_heap_resize_and_stack_limits() {
    let mut m = Machine::new(2 * LIMIT);
    m.install_writable(0, &[1, 2, 3]).unwrap();
    let p = m.heap_alloc(1, true).unwrap();
    assert_eq!(m.alloc(LIMIT - 3), Err("memory limit"));
    assert_eq!(m.heap_resize(p, LIMIT - 2), Err("memory limit"));
    assert_eq!(m.load(p, 8), Ok(0));
    m.heap_free(p).unwrap();
    assert_eq!(m.heap_alloc(LIMIT - 2, false), Err("memory limit"));
}
