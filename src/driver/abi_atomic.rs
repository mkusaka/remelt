// Compiled into the generated module for shared handle issuance.
// A handle names one staging area on its creating thread. Never reuse IDs.
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);
