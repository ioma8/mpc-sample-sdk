//! Setting trim bounds on the 1.3 page model.

use crate::platform::descent::State;
use crate::platform::selection::Selection;

/// Write the page model's trim fields directly.
///
/// # Safety
///
/// The selection must be current and live on its owning UI thread.
pub(super) unsafe fn apply(selection: &Selection, first: u32, last: u32) -> bool {
    // SAFETY: the caller guarantees the selection is current on its UI thread.
    if !unsafe { selection.is_current() } || first > last || last >= selection.frames() {
        return false;
    }
    let Some(layers) = State::at(selection.state()).layers() else {
        return false;
    };
    // SAFETY: the selection is current and `write_trim` re-checks the sample.
    unsafe { layers.write_trim(selection.sample(), first, last) }
}
