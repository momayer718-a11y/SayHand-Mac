use std::sync::atomic::{AtomicBool, Ordering};
pub static OPEN: AtomicBool = AtomicBool::new(false);
pub fn is_open() -> bool {
    OPEN.load(Ordering::Acquire)
}
