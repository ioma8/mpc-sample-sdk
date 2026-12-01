//! SHIFT and ERASE state tracked after the mod sees the button event.

use core::sync::atomic::{AtomicBool, Ordering};

/// Whether SHIFT is held, tracked by the SDK from the button hook.
static SHIFT: AtomicBool = AtomicBool::new(false);
/// Whether ERASE is held, tracked by the SDK from the button hook.
static ERASE: AtomicBool = AtomicBool::new(false);

/// Whether SHIFT is held right now.
#[must_use]
pub fn shift() -> bool {
    SHIFT.load(Ordering::Acquire)
}

/// Whether ERASE is held right now.
#[must_use]
pub fn erase() -> bool {
    ERASE.load(Ordering::Acquire)
}

/// Record the SHIFT state; the button site calls this after the mod decided.
pub(crate) fn set_shift(held: bool) {
    SHIFT.store(held, Ordering::Release);
}

/// Record the ERASE state; the button site calls this after the mod decided.
pub(crate) fn set_erase(held: bool) {
    ERASE.store(held, Ordering::Release);
}
