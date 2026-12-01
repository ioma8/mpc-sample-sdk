//! Replaying a captured button event through the app's own dispatcher.
//!
//! The replay helpers live with the hook that owns the displaced dispatcher;
//! the event types stay in `event`.

/// The app's own button dispatcher, for a mod that replays an event.
fn buttons_original() -> Option<unsafe extern "C" fn(usize)> {
    // SAFETY: written once at install.
    crate::sites::originals().buttons
}

/// Replay one key press/release on a button event captured on the current page.
///
/// Unlike [`replay_button`] this may run in a later callback, for example to
/// undo a page mode the app changed while a command ran. It first checks that
/// the event's context still looks like a live app object; the caller must
/// still ensure the event came from the page that is up now.
///
/// Returns false when the event has no context, the context is not a live app
/// object, or the button hook is missing.
///
/// # Safety
///
/// `event` must be the first 16 bytes of a button event the app dispatched on
/// the page that is current now, and this must run on that page's UI thread.
#[must_use]
pub unsafe fn replay_button_live(event: &[u8; 16], key: u8) -> bool {
    let Ok(word) = <[u8; 8]>::try_from(&event[..8]) else {
        return false;
    };
    let Ok(context) = usize::try_from(u64::from_le_bytes(word)) else {
        return false;
    };
    if !crate::image::is_app_object(context) {
        return false;
    }
    // SAFETY: the caller guarantees the event belongs to the current page and
    // the context check above proved it is still a live app object.
    unsafe { replay_button(event, key) }
}

/// Replay one key press/release on a captured button event.
///
/// Returns false when no event was captured or the button hook is missing.
///
/// # Safety
///
/// `event` must be the first 16 bytes of a button event captured during the
/// current callback, whose context and surface are still live.  Replaying it
/// later would dereference a stale app object.  A caller that keeps an event
/// across callbacks must use [`replay_button_live`], which checks the context.
#[must_use]
pub unsafe fn replay_button(event: &[u8; 16], key: u8) -> bool {
    let Some(original) = buttons_original() else {
        return false;
    };
    // A blank event has no context pointer; replaying it would dereference zero.
    if event[..8] == [0; 8] {
        return false;
    }
    let mut bytes = *event;
    bytes[8] = key;
    bytes[9] = 0x7f;
    // SAFETY: the captured event is the app's own and the original is its own
    // dispatcher.
    unsafe { original(bytes.as_ptr() as usize) };
    bytes[9] = 0;
    // SAFETY: as above.
    unsafe { original(bytes.as_ptr() as usize) };
    true
}
