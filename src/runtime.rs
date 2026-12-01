//! The installed mod and the callback dispatcher.
//!
//! The loader owns installation; this module owns what callbacks see while the
//! app runs.  Keeping the slot, the copied hooks and the reentry marker here
//! means `loader` is only "find, verify, install", and an event handler never
//! has to read installation state.

use core::cell::Cell;

use crate::event::{AudioHooks, InputHooks, Mod};

/// The installed mod, if any. Written once from the constructor, read from the
/// app's threads. The mutex enforces exclusive access without waiting.
static MODULE: std::sync::OnceLock<std::sync::Mutex<&'static mut dyn Mod>> =
    std::sync::OnceLock::new();

type PitchHook = fn(i32) -> (i32, i32);
pub(crate) static PITCH: std::sync::OnceLock<PitchHook> = std::sync::OnceLock::new();

/// The audio-side hooks, copied out of the mod at install.
///
/// Audio callbacks call these function pointers directly instead of taking the
/// module mutex, so a slow UI callback (Extract, a file write, a paint) can
/// never drop an audio block.
static AUDIO: std::sync::OnceLock<AudioHooks> = std::sync::OnceLock::new();
/// Independent live-input callbacks.
static INPUT: std::sync::OnceLock<InputHooks> = std::sync::OnceLock::new();

thread_local! {
    /// Whether this thread is already inside a mod callback.
    ///
    /// A nested callback (paint -> string constructor, audio -> native input)
    /// must not wait for itself and must not observe a second `&mut`.
    static IN_CALLBACK: Cell<bool> = const { Cell::new(false) };
}

/// Resets the per-thread reentry marker even if the callback unwinds.
struct Reentry;

impl Reentry {
    fn enter() -> Option<Self> {
        if IN_CALLBACK.with(Cell::get) {
            return None;
        }
        IN_CALLBACK.with(|flag| flag.set(true));
        Some(Self)
    }
}

impl Drop for Reentry {
    fn drop(&mut self) {
        IN_CALLBACK.with(|flag| flag.set(false));
    }
}

/// Copy the mod's independent hooks before it is published.
///
/// Called once by the loader; a second call is ignored.
pub(crate) fn set_hooks(audio: AudioHooks, input: InputHooks) {
    let _ = AUDIO.set(audio);
    let _ = INPUT.set(input);
}

/// Publish the installed mod. Returns false when a module is already set.
///
/// Called once by the loader, before [`Mod::on_start`].
pub(crate) fn publish(module: &'static mut dyn Mod) -> bool {
    MODULE.set(std::sync::Mutex::new(module)).is_ok()
}

#[cfg(test)]
pub(crate) fn test_lock_module() -> Option<std::sync::MutexGuard<'static, &'static mut dyn Mod>> {
    MODULE.get()?.lock().ok()
}

/// Run `f` with exclusive access to the installed mod from the UI side.
///
/// UI callbacks never wait: if another UI callback owns the slot (a native
/// operation re-entering from a second thread), the event is forwarded
/// unchanged.  Audio callbacks never take this slot, so there is nothing for a
/// UI callback to wait for.  A nested callback on the same thread observes
/// `None`, which prevents reentrant `&mut` aliasing.
pub fn with_mod<R>(f: impl FnOnce(&mut dyn Mod) -> R) -> Option<R> {
    dispatch(MODULE.get()?, f)
}

/// The audio hooks, or the empty set before install.
#[must_use]
pub fn audio_hooks() -> AudioHooks {
    AUDIO.get().copied().unwrap_or_default()
}

/// The independent live-input callbacks, if installed.
#[must_use]
pub fn input_hooks() -> InputHooks {
    INPUT.get().copied().unwrap_or_default()
}

/// Run `f` if no other UI callback owns the module.
fn dispatch<R>(
    slot: &std::sync::Mutex<&'static mut dyn Mod>,
    f: impl FnOnce(&mut dyn Mod) -> R,
) -> Option<R> {
    let _reentry = Reentry::enter()?;
    let mut module = match slot.try_lock() {
        Ok(module) => module,
        Err(std::sync::TryLockError::WouldBlock) => return None,
        Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
    };
    Some(f(&mut **module))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, mpsc};

    use super::dispatch;
    use crate::event::Mod;

    #[derive(Default)]
    struct Probe;

    impl Mod for Probe {}

    fn leaked() -> &'static mut dyn Mod {
        Box::leak(Box::new(Probe))
    }

    #[test]
    fn reentrant_dispatch_is_refused_instead_of_aliasing() {
        let slot: Mutex<&'static mut dyn Mod> = Mutex::new(leaked());
        let outer = dispatch(&slot, |_| {
            assert!(dispatch(&slot, |_| ()).is_none(), "reentry must see None");
            7_u8
        });
        assert_eq!(outer, Some(7));
        assert_eq!(dispatch(&slot, |_| 8_u8), Some(8));
    }

    #[test]
    fn a_ui_callback_does_not_wait_for_another_ui_callback() {
        let slot = Arc::new(Mutex::new(leaked()));
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let holder = {
            let slot = Arc::clone(&slot);
            std::thread::spawn(move || {
                dispatch(&slot, |_| {
                    started_tx.send(()).expect("started");
                    release_rx.recv().expect("release");
                })
            })
        };
        started_rx.recv().expect("UI callback running");
        // Waiting here would deadlock a native operation called from the first
        // callback; the second UI callback must be forwarded instead.
        assert!(dispatch(&slot, |_| ()).is_none());
        release_tx.send(()).expect("release holder");
        holder.join().expect("holder");
    }
}
