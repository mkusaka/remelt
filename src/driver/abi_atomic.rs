// Compiled into the generated module only for first-pointer exports.
// A handle names one staging area on its creating thread. Never reuse IDs.
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT_BUFFER: AtomicU64 = AtomicU64::new(1);
