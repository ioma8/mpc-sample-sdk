//! Input sites: buttons, pads, the encoder, surface events and pitch.
//!
//! Each handler decodes its native arguments, asks the mod (or the independent
//! input hook), and forwards the app's own displaced function when the event is
//! not consumed.

use core::sync::atomic::{AtomicU8, Ordering};

use crate::event::{
    self, ButtonEvent, CcEvent, EncoderEvent, Flow, PadAction, PadEvent, SurfaceEvent,
};
use crate::image;
use crate::runtime::with_mod;

use super::originals;

/// The recipient of each physical button's press. Keep this outside the mod
/// mutex so a busy/reentrant callback cannot route the matching release alone.
static BUTTON_OWNERS: [AtomicU8; 256] = [const { AtomicU8::new(0) }; 256];

pub(super) unsafe extern "C" fn sixteen_ctor(a: usize, b: usize, c: usize, d: usize) -> usize {
    // SAFETY: the original is the app's own constructor.
    unsafe {
        originals()
            .sixteen_ctor
            .map_or(0, |forward| forward(a, b, c, d))
    }
}

/// The app's 16 Levels note handler: pass it through.
///
/// # Safety
///
/// The app calls this with its own arguments.
pub(super) unsafe extern "C" fn sixteen_proc(app: usize, index: i32, out: usize) {
    // SAFETY: the original is the app's own handler.
    unsafe {
        if let Some(forward) = originals().sixteen_proc {
            forward(app, index, out);
        }
    }
}

/// Ask the mod for its decision on one event; forward when no mod is there.
pub(super) fn decide(call: impl FnOnce(&mut dyn event::Mod) -> Flow) -> Flow {
    with_mod(call).unwrap_or(Flow::Forward)
}

/// Keep a button's release with the recipient of its press, even when the mod
/// callback is unavailable for one edge.
fn button_flow(code: u32, pressed: bool, flow: Flow) -> Flow {
    let Some(owner) = usize::try_from(code)
        .ok()
        .and_then(|code| BUTTON_OWNERS.get(code))
    else {
        return flow;
    };
    if pressed {
        owner.store(if flow == Flow::Forward { 1 } else { 2 }, Ordering::Release);
        flow
    } else {
        match owner.swap(0, Ordering::AcqRel) {
            1 => Flow::Forward,
            2 => Flow::Consume,
            _ => flow,
        }
    }
}

/// The encoder: let the mod decide, then forward.
///
/// # Safety
///
/// The app calls this with its own surface and delta.
pub(super) unsafe extern "C" fn data(surface: usize, delta: i32) {
    let event = EncoderEvent { surface, delta };
    let flow = decide(|module| module.on_encoder(event));
    if flow == Flow::Forward {
        // SAFETY: the original is the app's own handler.
        unsafe {
            if let Some(forward) = originals().data {
                forward(surface, delta);
            }
        }
    }
}

/// Dispatch a pad event and complete its token after native forwarding.
fn dispatch_pad(
    hooks: event::InputHooks,
    event: PadEvent,
    fallback: impl FnOnce(PadEvent) -> Flow,
    forward: impl FnOnce() -> bool,
) {
    let response = hooks.pad.map_or_else(
        || event::PadResponse {
            flow: fallback(event),
            token: 0,
        },
        |handle| handle(event),
    );
    let sent = response.flow == Flow::Forward && forward();
    if response.token != 0
        && let Some(complete) = hooks.pad_complete
    {
        complete(event, response.token, sent);
    }
}

/// A pad press: let the mod decide, then forward.
///
/// # Safety
///
/// The app calls this with its own input object.
pub(super) unsafe extern "C" fn note_on(
    input: usize,
    source: i32,
    pad: i32,
    properties: usize,
    velocity: f32,
) {
    let event = PadEvent {
        action: PadAction::Press,
        input,
        source,
        pad,
        properties,
        velocity,
    };
    dispatch_pad(
        crate::runtime::input_hooks(),
        event,
        |event| decide(|module| module.on_pad(event)),
        || {
            if let Some(forward) = originals().note_on {
                // SAFETY: the firmware supplied these arguments to this hook.
                unsafe { forward(input, source, pad, properties, velocity) };
                true
            } else {
                false
            }
        },
    );
}

/// A control-surface event: let the mod decide, then forward.
///
/// # Safety
///
/// The app calls this with its own surface.
pub(super) unsafe extern "C" fn surface(surface: usize, code: i32, payload: usize) {
    let mut raw = [0_u8; 3];
    let decoded = payload != 0 && image::read(payload, &mut raw);
    let event = SurfaceEvent {
        surface,
        code,
        payload,
        kind: if decoded { raw[0] & 0xf0 } else { 0 },
        note: if decoded { raw[1] } else { 0 },
        velocity: if decoded { raw[2] } else { 0 },
    };
    let flow = crate::runtime::input_hooks().surface.map_or_else(
        || decide(|module| module.on_surface(event)),
        |handler| handler(event),
    );
    if flow == Flow::Forward {
        // SAFETY: the original is the app's own handler.
        unsafe {
            if let Some(forward) = originals().surface {
                event::with_surface_event(event, || forward(surface, code, payload));
            }
        }
    }
}

/// A pad release: let the mod decide, then forward.
///
/// # Safety
///
/// The app calls this with its own input object.
pub(super) unsafe extern "C" fn note_off(input: usize, source: i32, pad: i32) {
    let event = PadEvent {
        action: PadAction::Release,
        input,
        source,
        pad,
        properties: 0,
        velocity: 0.0,
    };
    dispatch_pad(
        crate::runtime::input_hooks(),
        event,
        |event| decide(|module| module.on_pad(event)),
        || {
            if let Some(forward) = originals().note_off {
                // SAFETY: the firmware supplied these arguments to this hook.
                unsafe { forward(input, source, pad) };
                true
            } else {
                false
            }
        },
    );
}

/// A control change: let the mod decide, then forward.
///
/// # Safety
///
/// The app calls this with its own event.
pub(super) unsafe extern "C" fn cc(event: usize, raw: u32, low: f32, range: f32) {
    let control = if event == 0 {
        0xffff
    } else {
        // SAFETY: the app's event keeps its control byte at +8.
        u32::from(unsafe { *(event as *const u8).add(8) })
    };
    let message = CcEvent {
        event,
        control,
        value: raw,
        low,
        range,
    };
    let flow = decide(|module| module.on_cc(message));
    if flow == Flow::Forward {
        // SAFETY: the original is the app's own handler.
        unsafe {
            if let Some(forward) = originals().cc {
                forward(event, raw, low, range);
            }
        }
    }
}

/// The property slot that carries the pitch's fine tune.  Slot 0, which the
/// app's own 16 Levels writer uses, is the semitones; one step of this slot is
/// a tenth of a semitone.
const FINE_TUNE_SLOT: u64 = 1;

/// Resolve a pitch without taking the module mutex when a lock-independent
/// hook is installed.
fn converted_pitch(applied: i32) -> (i32, i32) {
    if let Some(convert) = crate::runtime::PITCH.get() {
        convert(applied)
    } else {
        with_mod(|module| (module.on_pitch(applied), module.on_pitch_fine(applied)))
            .unwrap_or((applied, 0))
    }
}

/// The 16 Levels pitch setter: let the mod shift the applied offset.
///
/// # Safety
///
/// The app calls this with its own arguments.
pub(super) unsafe extern "C" fn pitch(app: usize, a: u64, b: u64, applied: i32) {
    let (offset, cents) = converted_pitch(applied);
    // SAFETY: the original is the app's own setter.
    unsafe {
        if let Some(forward) = originals().pitch {
            forward(app, a, b, offset);
            if cents != 0 {
                // The setter writes exactly one property slot per call, so the
                // cents need their own call: same event block, base 0, the slot
                // after the semitones.
                forward(app, FINE_TUNE_SLOT, 0, cents);
            }
        }
    }
}

/// A button: let the mod decide, then forward.
///
/// # Safety
///
/// The app calls this with its own event object.
pub(super) unsafe extern "C" fn buttons(event: usize) -> i32 {
    let code = if event == 0 {
        0
    } else {
        // SAFETY: the app's event keeps its key code at +8.
        u32::from(unsafe { *(event as *const u8).add(8) })
    };
    let value = if event == 0 {
        0
    } else {
        // SAFETY: and its value at +9.
        u32::from(unsafe { *(event as *const u8).add(9) })
    };
    let pressed = value == event::button::PRESSED;
    // The event's first word is its context; `+0x10` there is the surface.
    let surface = if event == 0 {
        0
    } else {
        image::read_pointer(event)
            .and_then(|context| image::read_pointer(context.wrapping_add(0x10)))
            .unwrap_or(0)
    };
    let mut bytes = [0_u8; 16];
    if event != 0 {
        // SAFETY: the app's button event is at least this long.
        unsafe { core::ptr::copy_nonoverlapping(event as *const u8, bytes.as_mut_ptr(), 16) };
    }
    let message = ButtonEvent {
        event,
        bytes,
        code,
        value,
        pressed,
        shift: crate::input::held::shift(),
        erase: crate::input::held::erase(),
        surface,
    };
    let flow = button_flow(code, pressed, decide(|module| module.on_button(message)));
    // Track the hold state after the mod has seen the event, so it sees the
    // state that was in effect when the key was pressed.
    if code == event::button::SHIFT {
        crate::input::held::set_shift(pressed);
    }
    if code == event::button::ERASE {
        crate::input::held::set_erase(pressed);
    }
    if flow == Flow::Forward {
        // SAFETY: the original is the app's own handler.
        unsafe {
            if let Some(forward) = originals().buttons {
                forward(event);
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::{button_flow, dispatch_pad};

    #[test]
    fn button_release_keeps_the_press_recipient_when_callback_availability_changes() {
        use crate::Flow;

        assert_eq!(button_flow(240, true, Flow::Consume), Flow::Consume);
        assert_eq!(button_flow(240, false, Flow::Forward), Flow::Consume);

        assert_eq!(button_flow(241, true, Flow::Forward), Flow::Forward);
        assert_eq!(button_flow(241, false, Flow::Consume), Flow::Forward);

        // An unmatched release keeps the callback's decision.
        assert_eq!(button_flow(242, false, Flow::Consume), Flow::Consume);
    }

    #[test]
    fn independent_pad_hook_completes_after_native_forwarding() {
        use core::sync::atomic::{AtomicUsize, Ordering};
        static ORDER: AtomicUsize = AtomicUsize::new(0);
        let event = crate::PadEvent {
            action: crate::PadAction::Press,
            input: 1,
            source: 2,
            pad: 3,
            properties: 0,
            velocity: 0.5,
        };
        let hooks = crate::InputHooks {
            pad: Some(|_| crate::PadResponse {
                flow: crate::Flow::Forward,
                token: 7,
            }),
            pad_complete: Some(|_, token, sent| {
                assert_eq!(token, 7);
                assert!(sent);
                assert_eq!(ORDER.load(Ordering::Acquire), 1);
                ORDER.store(2, Ordering::Release);
            }),
            ..crate::InputHooks::default()
        };
        ORDER.store(0, Ordering::Release);
        dispatch_pad(
            hooks,
            event,
            |_| panic!("UI fallback used"),
            || {
                ORDER.store(1, Ordering::Release);
                true
            },
        );
        assert_eq!(ORDER.load(Ordering::Acquire), 2);
    }

    use super::converted_pitch;
    use crate::event::Mod;

    #[derive(Default)]
    struct Dummy;

    impl Mod for Dummy {}

    #[test]
    fn the_pitch_hook_runs_while_the_module_mutex_is_held() {
        let module: &'static mut dyn Mod = Box::leak(Box::new(Dummy));
        let _ = crate::runtime::publish(module);
        let _ = crate::runtime::PITCH.set(|applied| (applied + 1, 5));
        let guard = crate::runtime::test_lock_module().expect("module lock");
        assert!(
            crate::runtime::with_mod(|_| ()).is_none(),
            "the test must really hold the module mutex"
        );
        assert_eq!(
            converted_pitch(7),
            (8, 5),
            "the lock-independent pitch hook must still convert the offset"
        );
        drop(guard);
    }
}
