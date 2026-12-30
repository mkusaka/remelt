// Compile the same helpers used in generated source with the host runtime.
// This also makes their branch counters visible in instrumented host tests.
use super::*;
include!("copy_prefix.rs");
include!("saved_location.rs");
include!("loop_load.rs");

#[test]
fn prefix_fallback_preserves_fuel_and_initialization() {
    let mut m = Machine::new(1024);
    let base = m.alloc(20).unwrap();
    let other = m.alloc(12).unwrap();
    m.store(base, 16, 0x1234).unwrap();
    m.install_global(&[1, 2, 3, 4]).unwrap();
    let ro = u64::from(GLOBAL_BASE) << 32;
    for (src, dst, end, fuel) in [
        (base, other, base + 6, 48),
        (base, other, other, 48),
        (base, other, other + 2, 48),
        (base, other, other + 6, 15),
        (base, other + 10, other + 16, 48),
        (ro + 1, other, other + 6, 48),
        (base + 19, other, other + 6, 48),
        (base, base + 1, base + 7, 48),
        (base, other, other + 6, 48),
    ] {
        m.refuel(fuel);
        assert_eq!(copy_prefix(&mut m, src, dst, end, 2, 8, true), Ok(0));
        assert_eq!(m.fuel, fuel);
        assert_eq!(m.load(other, 8), Err("uninitialized byte"));
        assert_eq!(m.load(base, 16), Ok(0x1234));
    }
    m.refuel(80);
    assert_eq!(
        copy_prefix(&mut m, base, base + 2, base + 20, 2, 8, true),
        Ok(16)
    );
    assert_eq!(m.fuel, 16);
    for i in (0..18).step_by(2) {
        assert_eq!(m.load(base + i, 16), Ok(0x1234));
    }
    assert_eq!(copy_prefix(&mut m, ro, other, other + 6, 2, 8, true), Ok(4));
    assert_eq!(m.fuel, 0);
    assert_eq!(m.load(other, 32), Ok(0x04030201));
    m.refuel(32);
    assert_eq!(
        copy_prefix(&mut m, base + 16, other, other + 6, 2, 10, false),
        Ok(4)
    );
    assert_eq!(m.fuel, 12);
    assert_eq!(m.load(other, 16), Ok(0x1234));
    assert_eq!(m.load(other + 2, 16), Err("uninitialized byte"));

    m.store(base + 2, 32, 0x44332211).unwrap();
    m.refuel(16);
    assert_eq!(
        copy_prefix(&mut m, base + 2, base, base + 6, 2, 8, true),
        Ok(4)
    );
    assert_eq!(m.load(base, 32), Ok(0x44332211));
    assert_eq!(m.fuel, 0);
}

#[test]
fn cached_load_rechecks_bytes_and_defers_readonly_store_errors() {
    let mut m = Machine::new(64);
    let ptr = m.alloc(5).unwrap();
    let slot = m.locate(ptr, 0).unwrap().0;
    assert_eq!(
        loop_load::<4>(&mut m, ptr + 2, Some(slot)),
        Err("out of bounds")
    );
    assert_eq!(
        loop_load::<4>(&mut m, ptr + 1, Some(slot)),
        Err("uninitialized byte")
    );
    m.store(ptr + 1, 32, 0x12345678).unwrap();
    for hint in [None, Some(slot)] {
        assert_eq!(
            loop_load::<4>(&mut m, ptr + 1, hint),
            Ok((0x12345678, Some(slot)))
        );
    }
    write_update::<4>(&mut m, ptr + 1, Some(slot), 0x98765432).unwrap();
    assert_eq!(
        loop_load::<4>(&mut m, ptr + 1, Some(slot)),
        Ok((0x98765432, Some(slot)))
    );
    m.install_global(&[9, 7, 5, 3]).unwrap();
    let ro = u64::from(GLOBAL_BASE) << 32;
    let (value, token) = loop_load::<2>(&mut m, ro, None).unwrap();
    assert_eq!(value, 0x0709);
    assert_eq!(loop_load::<4>(&mut m, ro, None), Ok((0x03050709, None)));
    assert_eq!(
        write_update::<4>(&mut m, ro, None, 1),
        Err("read-only global")
    );
    assert_eq!(
        loop_load::<2>(&mut m, ptr + 1, None),
        Ok((0x5432, Some(slot)))
    );
    write_update::<2>(&mut m, ptr + 1, Some(slot), 0x1111).unwrap();
    assert_eq!(m.load(ptr + 1, 32), Ok(0x98761111));
    assert_eq!(
        write_update::<2>(&mut m, ro, token, 1),
        Err("read-only global")
    );
    assert_eq!(m.load(ro, 16), Ok(value));
}
