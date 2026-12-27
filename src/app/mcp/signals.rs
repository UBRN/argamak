//! Ctrl-C, or a client that ends the server: noted, so that a read under way can finish its request
//! and leave the module as it was found.

use std::sync::atomic::{AtomicBool, Ordering};

static RECEIVED: AtomicBool = AtomicBool::new(false);
const INTERRUPT: i32 = 2;
const TERMINATE: i32 = 15;
const DEFAULT_ACTION: usize = 0;

unsafe extern "C" {
    /// The C library's `signal`, which every Unix program links.
    fn signal(number: i32, handler: usize) -> usize;
}

extern "C" fn note(number: i32) {
    RECEIVED.store(true, Ordering::SeqCst);
    // A second signal ends the program at once.
    // SAFETY: `signal` may be called from a signal handler.
    unsafe { signal(number, DEFAULT_ACTION) };
}

pub fn watch() {
    for number in [INTERRUPT, TERMINATE] {
        // SAFETY: the handler only stores a flag and calls `signal`.
        unsafe { signal(number, note as *const () as usize) };
    }
}

pub fn received() -> bool {
    RECEIVED.load(Ordering::SeqCst)
}
