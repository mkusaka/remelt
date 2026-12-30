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

#[test]
fn staged_cells_match_tracked_accesses() {
    let mut packed = Machine::new(100_000);
    let mut tracked = Machine::new(100_000);
    let input: Vec<u8> = (0..32).map(|x| (x * 37) as u8).collect();
    let p = packed.alloc_buffer(&input).unwrap();
    let q = packed.alloc_buffer(&input).unwrap();
    for base in [p, q] {
        assert_eq!(tracked.alloc(32), Ok(base));
        for (i, &byte) in input.iter().enumerate() {
            tracked.store(base + i as u64, 8, byte.into()).unwrap();
        }
    }
    for width in 1..=64 {
        let value = 0xe318_b007_2abc_650d_u64.rotate_left(width);
        for offset in [0, 1, 24, 25, 31, 32] {
            let ptr = p + offset;
            assert_eq!(
                packed.store(ptr, width, value),
                tracked.store(ptr, width, value)
            );
            assert_eq!(packed.load(ptr, width), tracked.load(ptr, width));
            // Reloading at the same width hides stale bits in the last byte.
            let n = width.div_ceil(8) as usize;
            if offset as usize + n <= input.len() {
                let expected = (value & (u64::MAX >> (64 - width))).to_le_bytes();
                assert_eq!(packed.dense_buffer(ptr, n), Ok(Some(&expected[..n])));
                for (i, &byte) in expected[..n].iter().enumerate() {
                    assert_eq!(tracked.load(ptr + i as u64, 8), Ok(u64::from(byte)));
                }
            }
        }
    }
    let ro = u64::from(GLOBAL_BASE) << 32;
    for m in [&mut packed, &mut tracked] {
        m.install_global(&input).unwrap();
        m.fill(p + 4, 0x17a, 7).unwrap();
        m.copy(q + 3, p + 1, 25, false).unwrap();
        m.copy(p + 7, ro + 5, 11, false).unwrap();
        m.copy(p, p + 1, 31, true).unwrap();
        m.copy(q + 1, q, 31, true).unwrap();
        assert_eq!(m.copy(q + 1, q, 31, false), Err("overlapping memcpy"));
        assert_eq!(copy_prefix(m, p, p + 3, p + 30, 2, 8, true), Ok(26));
        let (value, slot) = read_for_update::<4>(m, q + 7).unwrap();
        write_update::<4>(m, q + 7, slot, value ^ 0x5555_5555).unwrap();
        assert_eq!(
            loop_load::<4>(m, q + 7, slot),
            Ok((value ^ 0x5555_5555, slot))
        );
    }
    for base in [p, q] {
        assert!(packed.dense_buffer(base, 32).unwrap().is_some());
        for i in 0..32 {
            assert_eq!(packed.load(base + i, 8), tracked.load(base + i, 8));
        }
    }
    // Include a hole in a tracked source. Copying into a previously dense
    // range must import the hole without disturbing neighboring bytes.
    for m in [&mut packed, &mut tracked] {
        let temp = m.alloc(12).unwrap();
        m.copy(temp + 1, q + 2, 10, false).unwrap();
        m.copy(p + 5, temp, 12, false).unwrap();
        assert_eq!(m.dense_buffer(p, 32), Ok(None));
        assert_eq!(m.load(p + 5, 8), Err("uninitialized byte"));
        assert_eq!(m.load(p + 16, 8), Err("uninitialized byte"));
        m.copy(q, p + 5, 12, false).unwrap();
        assert_eq!(m.load(q, 8), Err("uninitialized byte"));
        m.fill(p + 5, 0x99, 1).unwrap();
        m.copy(p + 16, ro, 1, false).unwrap();
        m.copy(q, p + 5, 12, false).unwrap();
        assert_eq!(m.load(q, 8), Ok(0x99));
    }
    assert_eq!(packed.fuel, tracked.fuel);
    for base in [p, q] {
        assert_eq!(packed.access(base, 32), tracked.access(base, 32));
    }
}

#[test]
fn same_allocation_copy_checks_source_before_overlap() {
    let mut m = Machine::new(200);
    let discard = m.heap_alloc(1, false).unwrap();
    let p = m.alloc_buffer(&[1, 2, 3, 4, 5, 6]).unwrap();
    m.heap_free(discard).unwrap();
    // A moved allocation no longer occupies id - 1.
    assert_eq!(m.locate(p, 1).unwrap().0, 0);
    for is_move in [false, true] {
        for source in [p + 4, p + u64::from(u32::MAX)] {
            m.refuel(3);
            assert_eq!(m.copy(p + 3, source, 3, is_move), Err("out of bounds"));
            assert_eq!(m.fuel, 0);
        }
    }
    m.refuel(24);
    assert_eq!(m.copy(p, discard, 1, false), Err("invalid allocation"));
    assert_eq!(m.copy(p, p + 1, 3, false), Err("overlapping memcpy"));
    assert_eq!(m.copy(p + 2, p + 2, 4, false), Ok(()));
    assert_eq!(m.dense_buffer(p, 6).unwrap(), Some(&[1, 2, 3, 4, 5, 6][..]));
    assert_eq!(m.copy(p + 3, p, 3, false), Ok(()));
    assert_eq!(m.copy(p, p + 1, 4, true), Ok(()));
    assert_eq!(m.dense_buffer(p, 6).unwrap(), Some(&[2, 3, 1, 2, 2, 3][..]));
    assert_eq!(m.fuel, 9);
}

#[test]
fn dense_copy_window_preserves_overlapping_snapshots() {
    let input: Vec<u8> = (0..35).map(|i| (i * 57) as u8).collect();
    for n in [15, 16, 17] {
        for dst in 0..=input.len() - n {
            for src in 0..=input.len() - n {
                for moving in [false, true] {
                    let mut m = Machine::new(n as u64);
                    let p = m.alloc_buffer(&input).unwrap();
                    let result = m.copy(p + dst as u64, p + src as u64, n as u64, moving);
                    let mut expected = input.clone();
                    if !moving && src != dst && src.abs_diff(dst) < n {
                        assert_eq!(result, Err("overlapping memcpy"));
                    } else {
                        assert_eq!(result, Ok(()));
                        expected[dst..dst + n].copy_from_slice(&input[src..src + n]);
                    }
                    assert_eq!(m.fuel, 0);
                    assert_eq!(m.dense_buffer(p, input.len()).unwrap(), Some(&expected[..]));
                }
            }
        }
    }
    let mut m = Machine::new(15);
    let p = m.alloc_buffer(&input).unwrap();
    assert_eq!(m.copy(p, p + 1, 16, true), Err("out of fuel"));
    assert_eq!(m.fuel, 15);
    m.refuel(16);
    assert_eq!(m.copy(p + 1, p + 20, 16, true), Err("out of bounds"));
    assert_eq!(m.fuel, 0);
    assert_eq!(m.dense_buffer(p, input.len()).unwrap(), Some(&input[..]));
}

#[test]
fn formatted_paths_charge_before_a_complete_write() {
    for (fmt, first, second, expected, read) in [
        ("%lu", u64::MAX, 0, b"18446744073709551615".as_slice(), 0),
        ("%s/", 0, 0, b"\xffz/", 3),
        ("%s/%lu", 0, 52, b"\xffz/52", 3),
        ("/%lu%s", 0, 0, b"/0\xffz", 3),
    ] {
        let mut m = Machine::new(1000);
        let src = m.alloc_buffer(b"\xffz\0").unwrap();
        let x = if fmt.starts_with("%s") { src } else { first };
        let y = if fmt.ends_with("%s") { src } else { second };
        let original = vec![0xaa; expected.len() + 2];
        let dst = m.alloc_buffer(&original).unwrap();
        let n = expected.len() as u64;
        let fuel = read + n + 1;
        m.refuel(fuel - 1);
        assert_eq!(m.format_path(fmt, dst, x, y), Err("out of fuel"));
        assert_eq!(
            m.dense_buffer(dst, original.len()).unwrap(),
            Some(original.as_slice())
        );
        m.refuel(fuel);
        assert_eq!(m.format_path(fmt, dst + 2, x, y), Err("out of bounds"));
        assert_eq!(
            m.dense_buffer(dst, original.len()).unwrap(),
            Some(original.as_slice())
        );
        m.refuel(fuel);
        assert_eq!(m.format_path(fmt, dst, x, y), Ok(n));
        assert_eq!(m.fuel, 0);
        assert_eq!(m.dense_buffer(dst, expected.len()).unwrap(), Some(expected));
        assert_eq!(m.load(dst + n, 16), Ok(0xaa00));
    }
    let mut m = Machine::new(64);
    let p = m.alloc(2).unwrap();
    assert!(m.format_path("%s/", p, p, 0).is_err());
    assert!(m.format_path("%n", p, 0, 0).is_err());
}

#[test]
fn narrow_reads_mask_initialized_high_bits_in_every_storage_class() {
    let mut m = Machine::new(10_000);
    let bytes = [0xff; 9];
    let dense = m.alloc_buffer(&bytes).unwrap();
    let tracked = m.alloc(9).unwrap();
    m.fill(tracked, 255, 9).unwrap();
    m.install_global(&bytes).unwrap();
    for base in [dense, tracked, u64::from(GLOBAL_BASE) << 32] {
        for width in 1..=64 {
            let expected = u64::MAX >> (64 - width);
            assert_eq!(m.load(base + 1, width), Ok(expected));
        }
    }
}
