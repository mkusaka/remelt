pub fn observe() -> Vec<(Trap<u64>, u64, Vec<u8>)> {
    let mut out = vec![];
    let input: Vec<u8> = (0..32).map(|i| (i * 201 + 57) as u8).collect();
    for width in [8, 16, 32, 64] {
        for flags in 0..1u16 << (width / 8) {
            let mut m = Machine::new(1000);
            let p = m.alloc(9).unwrap();
            for i in 0..8 {
                if flags >> i & 1 != 0 {
                    m.store(p + 1 + i, 8, input[i as usize].into()).unwrap();
                }
            }
            for offset in [0, 1, 2, 8, 9, 0xffffffff] {
                out.push((m.load(p + offset, width), m.fuel, vec![]));
            }
        }
        for offset in 0..=33 {
            for value in [0, 1, !0, 0xffabc982e3130734, 1 << 63, 1 << 31, 1 << 15] {
                let mut m = Machine::new(1000);
                let p = m.alloc_buffer(&input).unwrap();
                let r = m.store(p + offset, width, value);
                out.push((
                    r.map(|()| 0),
                    m.fuel,
                    m.dense_buffer(p, 32).unwrap().unwrap().to_vec(),
                ));
            }
        }
    }
    for moved in [false, true] {
        for n in [0, 1, 15, 16, 17, 32, 33, 1001] {
            for src in (0..=33).chain([0xffffffff, 1 << 32]) {
                for dst in 0..=33 {
                    for compact in [false, true] {
                        let mut m = Machine::new(1000);
                        let heap = if compact {
                            Some(m.heap_alloc(1, true).unwrap())
                        } else {
                            None
                        };
                        let p = m.alloc_buffer(&input).unwrap();
                        if let Some(h) = heap {
                            m.heap_free(h).unwrap();
                        }
                        let r = m.copy(p + dst, p + src, n, moved);
                        out.push((
                            r.map(|()| 0),
                            m.fuel,
                            m.dense_buffer(p, 32).unwrap().unwrap().to_vec(),
                        ));
                    }
                }
            }
        }
    }
    out
}
