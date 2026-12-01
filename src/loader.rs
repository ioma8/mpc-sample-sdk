//! The mod lifecycle: find the app, verify that it is the tested firmware,
//! install the SDK's hooks, and hand control to the mod.
//!
//! A mod does not call any of this itself; it emits the [`crate::export_mod!`]
//! entry point once and implements [`crate::Mod`].

use core::fmt;

use crate::event::Mod;
use crate::image::{self, Firmware};
use crate::sites;

pub use crate::runtime::{audio_hooks, input_hooks, with_mod};

/// Why a mod could not be installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallError {
    /// The stock app is not loaded.
    NotFound,
    /// The loaded image is not the firmware this SDK was built against.
    WrongFirmware,
    /// Not one hook site could be installed.
    NoHooks,
}

/// Report an install failure unless it is the expected "not the app" case.
///
/// A preload is inherited by the launcher shell that execs the stock app, so
/// the SDK is initialized there too; [`InstallError::NotFound`] is normal for
/// that helper process and is not a mod failure.
pub fn note_install_error(error: InstallError) {
    if !matches!(error, InstallError::NotFound) {
        eprintln!("mpc-sample-sdk: mod not installed: {error}");
    }
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("the MPC Sample is not loaded"),
            Self::WrongFirmware => f.write_str("unsupported firmware image"),
            Self::NoHooks => f.write_str("no hook site could be installed"),
        }
    }
}

impl std::error::Error for InstallError {}

/// Whether a successful install has already run. A second call is a no-op so a
/// loader mistake cannot overwrite `ORIGINALS` with the patched sites' `None`.
static INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether every site word matches the tested firmware.
#[must_use]
pub fn firmware_ok(base: usize) -> bool {
    for (offset, expected) in crate::firmware::fingerprints() {
        let Some(word) = image::read_u32(base + offset) else {
            return false;
        };
        if word != expected {
            return false;
        }
    }
    true
}

/// The stock app's load address, or zero when it is not loaded.
#[must_use]
pub fn find_main() -> usize {
    Firmware::find().map_or(0, Firmware::base)
}

/// Install `module`: find and verify the firmware, install the hooks, and call
/// [`Mod::on_start`].
///
/// # Errors
///
/// Returns [`InstallError`] when the app is missing, the image is not the tested
/// firmware, or no hook site could be installed.
///
/// # Safety
///
/// Must run once, from the loader's `.init_array`, before the app's threads
/// start.  The module must stay alive for the life of the process.
pub unsafe fn install(module: &'static mut dyn Mod) -> Result<(), InstallError> {
    if INSTALLED.load(std::sync::atomic::Ordering::Acquire) {
        return Ok(());
    }
    let Some(firmware) = Firmware::find() else {
        return Err(InstallError::NotFound);
    };
    if !firmware_ok(firmware.base()) {
        return Err(InstallError::WrongFirmware);
    }
    // SAFETY: the image has passed the firmware fingerprint check.
    unsafe { image::set_base(firmware.base()) };

    // Keep the ALSA taps linked; they are resolved by name by the app.
    crate::audio::keep_exports();
    // SAFETY: verified image, one installation before application threads.
    if !unsafe { sites::install(firmware.base()) } {
        return Err(InstallError::NoHooks);
    }
    if let Some(hook) = module.pitch_hook() {
        let _ = crate::runtime::PITCH.set(hook);
    }
    crate::runtime::set_hooks(module.audio(), module.input());
    // Publish before on_start: a callback the mod triggers from its start hook
    // (a paint, a label assignment) must find the module, not an empty slot.
    if crate::runtime::publish(module) {
        let _ = with_mod(Mod::on_start);
        INSTALLED.store(true, std::sync::atomic::Ordering::Release);
    }
    Ok(())
}

/// Emit the `.init_array` entry point for a mod type.
///
/// The type must implement [`crate::Mod`] and [`Default`].
#[macro_export]
macro_rules! export_mod {
    ($ty:ty) => {
        #[used]
        #[cfg_attr(target_os = "linux", unsafe(link_section = ".init_array"))]
        static MPC_SDK_ENTRY: extern "C" fn() = {
            extern "C" fn start() {
                static mut MODULE: ::core::option::Option<$ty> = None;
                // SAFETY: the loader runs this once, before the app's threads.
                let module: &'static mut $ty = unsafe {
                    let slot = &mut *::core::ptr::addr_of_mut!(MODULE);
                    slot.get_or_insert_with(<$ty>::default)
                };
                // SAFETY: as above; the module lives for the process.
                if let Err(error) = unsafe { $crate::install(module) } {
                    // The app's stderr goes to the journal; a wrong firmware or
                    // a missing hook is otherwise indistinguishable from an
                    // inert mod. The launcher's inherited preload is expected
                    // to find no app and is not reported.
                    $crate::loader::note_install_error(error);
                }
            }
            start
        };
    };
}

#[cfg(test)]
mod tests {
    use super::firmware_ok;
    use crate::image::test_memory;

    /// Fixture bytes for every fingerprint word, laid out at `base`.
    fn tested_image(base: usize) -> Vec<(usize, Vec<u8>)> {
        crate::firmware::fingerprints()
            .map(|(offset, word)| (base + offset, word.to_le_bytes().to_vec()))
            .collect()
    }

    #[test]
    fn the_tested_firmware_passes_every_fingerprint_word() {
        let base = 0x4000_0000;
        assert!(test_memory::with(tested_image(base), || firmware_ok(base)));
    }

    #[test]
    fn one_wrong_word_refuses_the_whole_image() {
        let base = 0x4000_0000;
        let mut image = tested_image(base);
        image[20].1 = 0_u32.to_le_bytes().to_vec();
        assert!(!test_memory::with(image, || firmware_ok(base)));
    }

    #[test]
    fn a_zero_image_is_not_the_firmware() {
        assert!(!firmware_ok(0));
    }
}
