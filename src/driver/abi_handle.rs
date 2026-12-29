fn remelt_issue() -> Option<u64> {
    let mut id = NEXT_HANDLE.load(Ordering::Relaxed);
    loop {
        match NEXT_HANDLE.compare_exchange(
            id,
            id.checked_add(1)?,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break,
            Err(current) => id = current,
        }
    }
    Some(id)
}
