//! The system sites: lighting, sample service, repaint, text, writer and MIDI.

use crate::event::Flow;
use crate::midi::{self, NoteEvent};
use crate::platform::{control, sample, writer};
use crate::runtime::with_mod;

use super::{input, originals};

/// The AC50 per-pad lighting callback: apply the mod's override, then forward.
///
/// The callback receives the sender, a pointer to the native `PadLight`
/// (`RGB | brightness_float << 32`) and the zero-based pad.
///
/// # Safety
///
/// The app calls this with its own sender, `PadLight` and pad index.
pub(super) unsafe extern "C" fn lighting(sender: usize, light: *mut u64, pad: u8) {
    let native = if light.is_null() {
        0
    } else {
        // SAFETY: the app passes its live PadLight for this callback.
        unsafe { *light }
    };
    crate::platform::lighting::observe(sender, pad, native);
    if let Some(forward) = originals().lighting {
        if light.is_null() {
            // SAFETY: forward exactly the null pointer supplied by the app.
            unsafe { forward(sender, light, pad) };
        } else {
            // SAFETY: the app supplies its live, exclusively writable value.
            let value = unsafe { &mut *light };
            with_light_override(
                value,
                crate::platform::lighting::override_light(pad),
                |value| {
                    // SAFETY: sender and light came from this native callback.
                    unsafe { forward(sender, core::ptr::from_mut(value), pad) };
                },
            );
        }
    }
}

/// Forward the override without changing the app's retained native light.
pub(super) fn with_light_override(
    value: &mut u64,
    replacement: Option<u64>,
    forward: impl FnOnce(&mut u64),
) {
    let original = *value;
    if let Some(replacement) = replacement {
        *value = replacement;
    }
    forward(value);
    *value = original;
}

/// Invalidate the sender before either native destructor tears it down.
pub(super) unsafe extern "C" fn lighting_dtor(sender: usize) {
    crate::platform::lighting::forget_sender(sender);
    if let Some(forward) = originals().lighting_dtor {
        // SAFETY: the firmware supplied this object to its original destructor.
        unsafe { forward(sender) };
    }
}

pub(super) unsafe extern "C" fn lighting_delete(sender: usize) {
    crate::platform::lighting::forget_sender(sender);
    if let Some(forward) = originals().lighting_delete {
        // SAFETY: the firmware supplied this object to its original destructor.
        unsafe { forward(sender) };
    }
}

pub(super) unsafe extern "C" fn sample_service_ctor(
    service: usize,
    first: usize,
    second: usize,
    third: usize,
    fourth: usize,
) {
    // SAFETY: site 16 is this constructor and the app supplies its arguments.
    let forward = originals().sample_service;
    if let Some(forward) = forward {
        // SAFETY: this forwards the original constructor arguments unchanged.
        unsafe { forward(service, first, second, third, fourth) };
        sample::remember_service(service);
    }
}

/// Invalidate the observed service before the firmware destroys it.
pub(super) unsafe extern "C" fn sample_service_dtor(service: usize) {
    sample::forget_service(service);
    if let Some(forward) = originals().sample_service_dtor {
        // SAFETY: the firmware supplied this object to its original destructor.
        unsafe { forward(service) };
    }
}

/// The deleting destructor has a separate inlined body on this firmware.
pub(super) unsafe extern "C" fn sample_service_delete(service: usize) {
    sample::forget_service(service);
    if let Some(forward) = originals().sample_service_delete {
        // SAFETY: the firmware supplied this object to its original destructor.
        unsafe { forward(service) };
    }
}

/// The app's 16 Levels view constructor: pass it through.
///
/// # Safety
///
/// The app calls this with its own arguments.
/// A repaint: pass it through.
///
/// # Safety
///
/// The app calls this with its own component and rectangles.
pub(super) unsafe extern "C" fn repaint(component: usize, a: u64, b: u64) {
    // SAFETY: the original is the app's own repaint.
    unsafe {
        if let Some(forward) = originals().repaint {
            forward(component, a, b);
        }
    }
    let _ = with_mod(|module| module.on_repaint(component));
}

/// A label assignment: let the mod rename it, then forward.
///
/// # Safety
///
/// `text` must be a NUL-terminated string.
pub(super) unsafe extern "C" fn str_assign(dest: usize, text: *const u8) {
    let mut chosen = text;
    if !text.is_null() {
        // SAFETY: the caller promises a NUL-terminated string.
        let label = unsafe { core::ffi::CStr::from_ptr(text.cast()) };
        if let Some(replacement) =
            with_mod(|module| module.on_text_assignment(dest, label)).flatten()
        {
            chosen = replacement.as_ptr().cast();
        }
    }
    // SAFETY: the original is the app's own assignment.
    unsafe {
        if let Some(forward) = originals().str_assign {
            forward(dest, chosen);
        }
    }
}

/// The app's writer: hand the block to the substitute.
///
/// # Safety
///
/// The app calls this with its own block.
pub(super) unsafe extern "C" fn writer_entry(closure: usize, block: *mut u8) {
    // SAFETY: the original is the app's own writer.
    let forward = originals().writer;
    // SAFETY: the caller passed the app's arguments.
    unsafe { writer::substitute(closure, block, forward) };
}

/// A MIDI note: let the mod decide, then forward (and restore).
///
/// # Safety
///
/// The app calls this with its own event.
pub(super) unsafe extern "C" fn note(app: usize, context: usize, event: *mut u8, source: usize) {
    // SAFETY: the original is the app's own setter, when the site is installed.
    let pitch_off = originals().pitch;
    // The event is the app's writable object for the duration of this hook.
    let storage: &mut [u8] = if event.is_null() {
        &mut []
    } else {
        // SAFETY: the app promises exclusive writability for one event.
        unsafe { core::slice::from_raw_parts_mut(event, midi::EVENT_BYTES) }
    };
    // SAFETY: the site supplies the app's own displaced pitch setter.
    let mut message = unsafe { NoteEvent::new(app, context, storage, source as u64, pitch_off) };
    let flow = if let Some(handler) = crate::runtime::input_hooks().note {
        handler(&mut message)
    } else {
        input::decide(|module| module.on_note(&mut message))
    };
    match flow {
        Flow::Forward if message.is_replayed() => {
            // SAFETY: the original is the app's own dispatcher.
            unsafe {
                if let Some(forward) = originals().note {
                    forward(
                        app,
                        message.forward_context(),
                        message.pointer() as usize,
                        usize::try_from(message.forward_source()).unwrap_or(usize::MAX),
                    );
                }
            }
            message.restore();
        }
        Flow::Forward => {
            message.restore();
            // SAFETY: the original is the app's own dispatcher.
            unsafe {
                if let Some(forward) = originals().note {
                    forward(app, context, message.pointer() as usize, source);
                }
            }
        }
        Flow::Consume => message.restore(),
    }
}

/// The control-surface setter: learn the surface and pass the call on.
///
/// # Safety
///
/// The app calls this with its own objects.
pub(super) unsafe extern "C" fn control_entry(
    control: usize,
    surface: usize,
    id: i32,
    op: i32,
    value: f32,
) -> usize {
    // SAFETY: the app's own objects.
    unsafe { control::hook(control, surface, id, op, value) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn lighting_override_does_not_replace_the_native_value() {
        let mut native = 42_u64;
        super::with_light_override(&mut native, Some(99), |sent| assert_eq!(*sent, 99));
        assert_eq!(native, 42);
    }
}
