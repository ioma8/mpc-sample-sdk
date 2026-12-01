//! The hook sites: the only code in the SDK that runs inside the app.
//!
//! Each site decodes its arguments into an event, calls the mod, and then either
//! forwards the app's own displaced function or swallows the event.  The
//! displaced functions are stored here; the handlers read them from this module.

use core::sync::atomic::{AtomicBool, Ordering};

use crate::draw::Repaint;
use crate::event::Flow;
use crate::hook;
use crate::runtime::with_mod;

pub(crate) mod extract;
pub(crate) mod input;
pub(crate) mod paint;
pub(crate) mod replay;
use crate::midi::{self, NoteEvent};
use crate::platform::{control, extract as platform_extract, sample, writer};

/// One site: its image offset and the handler to put there.
struct Site {
    offset: usize,
    handler: *const (),
}

/// Held by `note_on` and `note_off` so a mod can see them by name.
static NOTE_ON_OK: AtomicBool = AtomicBool::new(false);
/// Held by `note_off`.
static NOTE_OFF_OK: AtomicBool = AtomicBool::new(false);
/// Whether both note hooks are installed.
#[must_use]
pub(crate) fn notes_ready() -> bool {
    NOTE_ON_OK.load(Ordering::Acquire) && NOTE_OFF_OK.load(Ordering::Acquire)
}

/// The displaced function of every installed site, each typed by its signature.
///
/// A field is `None` when its site was not installed. The value is written once,
/// before the branches are published, and cleared only if installation fails
/// before any branch is live.
#[derive(Clone, Copy, Default)]
pub(crate) struct Originals {
    pub(crate) sixteen_ctor: Option<unsafe extern "C" fn(usize, usize, usize, usize) -> usize>,
    pub(crate) sixteen_proc: Option<unsafe extern "C" fn(usize, i32, usize)>,
    pub(crate) data: Option<unsafe extern "C" fn(usize, i32)>,
    pub(crate) note_on: Option<unsafe extern "C" fn(usize, i32, i32, usize, f32)>,
    pub(crate) surface: Option<unsafe extern "C" fn(usize, i32, usize)>,
    pub(crate) note_off: Option<unsafe extern "C" fn(usize, i32, i32)>,
    pub(crate) cc: Option<unsafe extern "C" fn(usize, u32, f32, f32)>,
    pub(crate) pitch: Option<midi::PitchOffset>,
    pub(crate) buttons: Option<unsafe extern "C" fn(usize)>,
    pub(crate) repaint: Option<Repaint>,
    pub(crate) str_assign: Option<unsafe extern "C" fn(usize, *const u8)>,
    pub(crate) extract_ctor: Option<platform_extract::Constructor>,
    pub(crate) extract_exec: Option<platform_extract::Command>,
    pub(crate) extract_free_pad: Option<unsafe extern "C" fn(usize) -> u64>,
    pub(crate) writer: Option<writer::Writer>,
    pub(crate) note: Option<unsafe extern "C" fn(usize, usize, usize, usize)>,
    pub(crate) control: Option<control::SetControl>,
    pub(crate) sample_service: Option<unsafe extern "C" fn(usize, usize, usize, usize, usize)>,
    pub(crate) lighting: Option<unsafe extern "C" fn(usize, *mut u64, u8)>,
    pub(crate) sample_service_dtor: Option<unsafe extern "C" fn(usize)>,
    pub(crate) sample_service_delete: Option<unsafe extern "C" fn(usize)>,
    pub(crate) lighting_dtor: Option<unsafe extern "C" fn(usize)>,
    pub(crate) lighting_delete: Option<unsafe extern "C" fn(usize)>,
}

/// The trampolines `hook::prepare` returned, in table order.
const SITES: usize = 23;

impl Originals {
    /// Type each prepared trampoline by the signature of its site.
    ///
    /// # Safety
    ///
    /// Each address must be the trampoline `hook::prepare` returned for the site
    /// at that index of [`table`].
    unsafe fn from_trampolines(trampolines: &[Option<usize>; SITES]) -> Self {
        // SAFETY: the caller's contract; each field names its site's signature.
        unsafe {
            Self {
                sixteen_ctor: typed(trampolines[index::SIXTEEN_CTOR]),
                sixteen_proc: typed(trampolines[index::SIXTEEN_PROC]),
                data: typed(trampolines[index::DATA]),
                note_on: typed(trampolines[index::NOTE_ON]),
                surface: typed(trampolines[index::SURFACE]),
                note_off: typed(trampolines[index::NOTE_OFF]),
                cc: typed(trampolines[index::CC]),
                pitch: typed(trampolines[index::PITCH]),
                buttons: typed(trampolines[index::BUTTONS]),
                repaint: typed(trampolines[index::REPAINT]),
                str_assign: typed(trampolines[index::STR_ASSIGN]),
                extract_ctor: typed(trampolines[index::EXTRACT_CTOR]),
                extract_exec: typed(trampolines[index::EXTRACT_EXEC]),
                writer: typed(trampolines[index::WRITER]),
                note: typed(trampolines[index::NOTE]),
                control: typed(trampolines[index::CONTROL]),
                sample_service: typed(trampolines[index::SAMPLE_SERVICE]),
                lighting: typed(trampolines[index::LIGHTING]),
                sample_service_dtor: typed(trampolines[index::SAMPLE_SERVICE_DTOR]),
                sample_service_delete: typed(trampolines[index::SAMPLE_SERVICE_DELETE]),
                lighting_dtor: typed(trampolines[index::LIGHTING_DTOR]),
                lighting_delete: typed(trampolines[index::LIGHTING_DELETE]),
                extract_free_pad: typed(trampolines[index::EXTRACT_FREE_PAD]),
            }
        }
    }
}

/// Reinterpret a prepared trampoline as the displaced function's type.
///
/// # Safety
///
/// `T` must be the signature of the function at this address.
unsafe fn typed<T: Copy>(address: Option<usize>) -> Option<T> {
    // SAFETY: the caller names the signature; both types are one pointer wide.
    address.map(|address| unsafe { core::mem::transmute_copy::<usize, T>(&address) })
}

/// The static every hook reads its displaced function from.
static mut ORIGINALS: Option<Originals> = None;

/// The displaced functions of the installed sites.
#[must_use]
pub(crate) fn originals() -> Originals {
    // SAFETY: written once before any branch is published, and never while a
    // handler can read it.
    unsafe { ORIGINALS }.unwrap_or_default()
}

/// Install every site and return whether any of them took.
///
/// # Safety
/// `base` must be the verified firmware image. Run once before app threads start.
pub(crate) unsafe fn install(base: usize) -> bool {
    let mut trampolines = [None; SITES];
    for (site, slot) in table().iter().zip(trampolines.iter_mut()) {
        // SAFETY: every offset is from the tested image and every handler has
        // the site's signature.  This only prepares the trampoline; the site
        // stays untouched until `hook::commit`.
        *slot = unsafe { hook::prepare(base, site.offset, site.handler as usize) };
    }
    let installed = trampolines.iter().flatten().count();
    if installed == 0 {
        hook::abort();
        return false;
    }
    // SAFETY: each address is the trampoline prepared for its site above.
    unsafe { ORIGINALS = Some(Originals::from_trampolines(&trampolines)) };
    // Seal the code pages first, then publish every branch.  A failure here
    // restores any site already patched and leaves the app unmodified.
    let committed = hook::commit();
    if !committed && !hook::touched() {
        // SAFETY: no branch is live, so no handler reads the originals.
        unsafe { ORIGINALS = None };
        return false;
    }
    // A rollback failure can leave a branch live even though installation
    // reports failure.  Its handler still forwards through ORIGINALS, so finish
    // the bookkeeping and let the loader refuse the mod; the app keeps working.
    // SAFETY: the site table has this entry.
    if originals().note_on.is_some() {
        NOTE_ON_OK.store(true, Ordering::Release);
    }
    // SAFETY: the site table has this entry.
    if originals().note_off.is_some() {
        NOTE_OFF_OK.store(true, Ordering::Release);
    }
    // The trampolines are the app's own functions; each service records the
    // ones it needs instead of reaching back into this module.
    extract::record(originals().extract_ctor, originals().extract_exec);
    extract::record_free_pad(originals().extract_free_pad);
    control::record(originals().control);
    sample::set_lifecycle_ready(
        originals().sample_service.is_some()
            && originals().sample_service_dtor.is_some()
            && originals().sample_service_delete.is_some(),
    );
    crate::platform::lighting::record_forward(originals().lighting);
    crate::platform::lighting::set_lifecycle_ready(
        originals().lighting.is_some()
            && originals().lighting_dtor.is_some()
            && originals().lighting_delete.is_some(),
    );
    // The paint hooks are best effort: other features work without them, so a
    // failure does not refuse the mod, but the mod can see it.
    paint::set_ready(
        paint::install_paint(base),
        paint::install_project_save_paint(base),
    );
    committed
}

/// One index per site, used by both the table and the typed originals so a
/// reorder cannot silently give a trampoline another function's signature.
mod index {
    pub(super) const SIXTEEN_CTOR: usize = 0;
    pub(super) const SIXTEEN_PROC: usize = 1;
    pub(super) const DATA: usize = 2;
    pub(super) const NOTE_ON: usize = 3;
    pub(super) const SURFACE: usize = 4;
    pub(super) const NOTE_OFF: usize = 5;
    pub(super) const CC: usize = 6;
    pub(super) const PITCH: usize = 7;
    pub(super) const BUTTONS: usize = 8;
    pub(super) const REPAINT: usize = 9;
    pub(super) const STR_ASSIGN: usize = 10;
    pub(super) const EXTRACT_CTOR: usize = 11;
    pub(super) const EXTRACT_EXEC: usize = 12;
    pub(super) const WRITER: usize = 13;
    pub(super) const NOTE: usize = 14;
    pub(super) const CONTROL: usize = 15;
    pub(super) const SAMPLE_SERVICE: usize = 16;
    pub(super) const LIGHTING: usize = 17;
    pub(super) const SAMPLE_SERVICE_DTOR: usize = 18;
    pub(super) const SAMPLE_SERVICE_DELETE: usize = 19;
    pub(super) const LIGHTING_DTOR: usize = 20;
    pub(super) const LIGHTING_DELETE: usize = 21;
    pub(super) const EXTRACT_FREE_PAD: usize = 22;
}

/// The site table, in install order.
fn table() -> [Site; SITES] {
    [
        Site {
            offset: crate::firmware::SIXTEEN_CTOR.offset,
            handler: input::sixteen_ctor as *const (),
        },
        Site {
            offset: crate::firmware::SIXTEEN_PROC.offset,
            handler: input::sixteen_proc as *const (),
        },
        Site {
            offset: crate::firmware::DATA_HOOK.offset,
            handler: input::data as *const (),
        },
        Site {
            offset: crate::firmware::NOTE_ON.offset,
            handler: input::note_on as *const (),
        },
        Site {
            offset: crate::firmware::SURFACE.offset,
            handler: input::surface as *const (),
        },
        Site {
            offset: crate::firmware::NOTE_OFF.offset,
            handler: input::note_off as *const (),
        },
        Site {
            offset: crate::firmware::CC.offset,
            handler: input::cc as *const (),
        },
        Site {
            offset: crate::firmware::PITCH.offset,
            handler: input::pitch as *const (),
        },
        Site {
            offset: crate::firmware::BUTTONS.offset,
            handler: input::buttons as *const (),
        },
        Site {
            offset: crate::firmware::REPAINT.offset,
            handler: repaint as *const (),
        },
        Site {
            offset: crate::firmware::STRING_FROM_C.offset,
            handler: str_assign as *const (),
        },
        Site {
            offset: crate::firmware::EXTRACT_CTOR.offset,
            handler: extract::ctor_entry as *const (),
        },
        Site {
            offset: crate::firmware::EXTRACT_EXEC.offset,
            handler: extract::exec_entry as *const (),
        },
        Site {
            offset: crate::firmware::WRITER.offset,
            handler: writer_entry as *const (),
        },
        Site {
            offset: crate::firmware::NOTE.offset,
            handler: note as *const (),
        },
        Site {
            offset: crate::firmware::CONTROL.offset,
            handler: control_entry as *const (),
        },
        Site {
            offset: crate::firmware::SAMPLE_SERVICE_CTOR.offset,
            handler: sample_service_ctor as *const (),
        },
        Site {
            offset: crate::firmware::LIGHTING.offset,
            handler: lighting as *const (),
        },
        Site {
            offset: crate::firmware::SAMPLE_SERVICE_DTOR.offset,
            handler: sample_service_dtor as *const (),
        },
        Site {
            offset: crate::firmware::SAMPLE_SERVICE_DELETE.offset,
            handler: sample_service_delete as *const (),
        },
        Site {
            offset: crate::firmware::LIGHTING_DTOR.offset,
            handler: lighting_dtor as *const (),
        },
        Site {
            offset: crate::firmware::LIGHTING_DELETE.offset,
            handler: lighting_delete as *const (),
        },
        Site {
            offset: crate::firmware::EXTRACT_FREE_PAD.offset,
            handler: extract::free_pad_entry as *const (),
        },
    ]
}

/// The AC50 per-pad lighting callback: apply the mod's override, then forward.
///
/// The callback receives the sender, a pointer to the native `PadLight`
/// (`RGB | brightness_float << 32`) and the zero-based pad.
///
/// # Safety
///
/// The app calls this with its own sender, `PadLight` and pad index.
unsafe extern "C" fn lighting(sender: usize, light: *mut u64, pad: u8) {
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
fn with_light_override(value: &mut u64, replacement: Option<u64>, forward: impl FnOnce(&mut u64)) {
    let original = *value;
    if let Some(replacement) = replacement {
        *value = replacement;
    }
    forward(value);
    *value = original;
}

/// Invalidate the sender before either native destructor tears it down.
unsafe extern "C" fn lighting_dtor(sender: usize) {
    crate::platform::lighting::forget_sender(sender);
    if let Some(forward) = originals().lighting_dtor {
        // SAFETY: the firmware supplied this object to its original destructor.
        unsafe { forward(sender) };
    }
}

unsafe extern "C" fn lighting_delete(sender: usize) {
    crate::platform::lighting::forget_sender(sender);
    if let Some(forward) = originals().lighting_delete {
        // SAFETY: the firmware supplied this object to its original destructor.
        unsafe { forward(sender) };
    }
}

unsafe extern "C" fn sample_service_ctor(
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
unsafe extern "C" fn sample_service_dtor(service: usize) {
    sample::forget_service(service);
    if let Some(forward) = originals().sample_service_dtor {
        // SAFETY: the firmware supplied this object to its original destructor.
        unsafe { forward(service) };
    }
}

/// The deleting destructor has a separate inlined body on this firmware.
unsafe extern "C" fn sample_service_delete(service: usize) {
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
unsafe extern "C" fn repaint(component: usize, a: u64, b: u64) {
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
unsafe extern "C" fn str_assign(dest: usize, text: *const u8) {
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
unsafe extern "C" fn writer_entry(closure: usize, block: *mut u8) {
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
unsafe extern "C" fn note(app: usize, context: usize, event: *mut u8, source: usize) {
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
unsafe extern "C" fn control_entry(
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
    use super::{notes_ready, table};

    #[test]
    fn lighting_override_does_not_replace_the_native_value() {
        let mut native = 42_u64;
        super::with_light_override(&mut native, Some(99), |sent| assert_eq!(*sent, 99));
        assert_eq!(native, 42);
    }

    #[test]
    fn the_table_has_one_entry_per_site() {
        assert_eq!(table().len(), super::SITES);
        assert!(!notes_ready());
    }

    #[test]
    fn the_site_table_and_the_originals_share_one_order() {
        use super::index;
        let expected = [
            (index::SIXTEEN_CTOR, crate::firmware::SIXTEEN_CTOR.offset),
            (index::SIXTEEN_PROC, crate::firmware::SIXTEEN_PROC.offset),
            (index::DATA, crate::firmware::DATA_HOOK.offset),
            (index::NOTE_ON, crate::firmware::NOTE_ON.offset),
            (index::SURFACE, crate::firmware::SURFACE.offset),
            (index::NOTE_OFF, crate::firmware::NOTE_OFF.offset),
            (index::CC, crate::firmware::CC.offset),
            (index::PITCH, crate::firmware::PITCH.offset),
            (index::BUTTONS, crate::firmware::BUTTONS.offset),
            (index::REPAINT, crate::firmware::REPAINT.offset),
            (index::STR_ASSIGN, crate::firmware::STRING_FROM_C.offset),
            (index::EXTRACT_CTOR, crate::firmware::EXTRACT_CTOR.offset),
            (index::EXTRACT_EXEC, crate::firmware::EXTRACT_EXEC.offset),
            (index::WRITER, crate::firmware::WRITER.offset),
            (index::NOTE, crate::firmware::NOTE.offset),
            (index::CONTROL, crate::firmware::CONTROL.offset),
            (
                index::SAMPLE_SERVICE,
                crate::firmware::SAMPLE_SERVICE_CTOR.offset,
            ),
            (index::LIGHTING, crate::firmware::LIGHTING.offset),
            (
                index::SAMPLE_SERVICE_DTOR,
                crate::firmware::SAMPLE_SERVICE_DTOR.offset,
            ),
            (
                index::SAMPLE_SERVICE_DELETE,
                crate::firmware::SAMPLE_SERVICE_DELETE.offset,
            ),
            (index::LIGHTING_DTOR, crate::firmware::LIGHTING_DTOR.offset),
            (
                index::LIGHTING_DELETE,
                crate::firmware::LIGHTING_DELETE.offset,
            ),
            (
                index::EXTRACT_FREE_PAD,
                crate::firmware::EXTRACT_FREE_PAD.offset,
            ),
        ];
        let mut seen = [false; super::SITES];
        for (slot, offset) in expected {
            assert_eq!(table()[slot].offset, offset, "site {slot}");
            assert!(
                !table()[slot].handler.is_null(),
                "site {slot} has no handler"
            );
            assert!(!seen[slot], "site {slot} listed twice");
            seen[slot] = true;
        }
        assert!(seen.iter().all(|seen| *seen));
    }
}
