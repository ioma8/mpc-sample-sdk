//! Setting trim bounds through the 1.4 native control surface.

use crate::image;
use crate::platform::selection::{self, Selection};
use crate::platform::{control, pads};

/// Resolve the control context and program for the visible page.
///
/// # Safety
///
/// The selection must be live on the UI thread.
unsafe fn trim_control(selection: &Selection) -> Option<(usize, usize)> {
    // SAFETY: the caller guarantees the page is live on its UI thread.
    if !unsafe { selection.is_current() } {
        return None;
    }
    let first = image::read_pointer(selection.screen().checked_add(0x110)?)?;
    // The trim chain's second connector is at `+0x168` on both builds; it is
    // not the 1.4 chop binding (`layout::SCREEN_CHOP_BINDING` is `+0x1a8`).
    let second = image::read_pointer(selection.screen().checked_add(0x168)?)?;
    let control = image::read_pointer(first.checked_add(0x50)?)?;
    if control == 0 || image::read_pointer(second.checked_add(0x20)?)? != control {
        return None;
    }
    if !image::is_app_object(control) {
        return None;
    }
    Some((control, selection::program(selection.state())?))
}

/// Apply the bounds on the page's selected pad.
///
/// # Safety
///
/// The selection must be current and live on its owning UI thread.
pub(super) unsafe fn apply(selection: &Selection, first: u32, last: u32) -> bool {
    if first > last || last >= selection.frames() || control::original().is_none() {
        return false;
    }
    // SAFETY: the caller's live selection; this validates it and resolves the
    // native control context.
    let Some((control, surface)) = (unsafe { trim_control(selection) }) else {
        return false;
    };
    let Some(pad) = pads::pad_for_state(surface, selection.state()) else {
        return false;
    };
    // SAFETY: the control context, surface and pad were validated against the
    // live page; `set_trim` resets start before changing the end.
    unsafe {
        control::set_trim(control, surface, pad, first, last.saturating_add(1));
    }
    true
}
