//! Patching the native Extract command's range for one call.
//!
//! The command is the app's own object.  A patch is all-or-nothing: every field
//! is restored before the call returns, and a partial failure restores what was
//! already written.

/// Where the command points at its settings object.
pub(crate) const SETTINGS: usize = 0x60;
/// Where the settings object keeps the range start.
pub(crate) const RANGE_START: usize = 0x78;
/// Where it keeps the range end.
pub(crate) const RANGE_END: usize = 0xd0;
/// Where the command keeps an explicit destination pad.
pub(crate) const DESTINATION: usize = 0x58;

/// Read eight bytes.
pub(crate) fn read_u64(address: usize) -> Option<u64> {
    let mut buffer = [0_u8; 8];
    crate::image::read(address, &mut buffer).then(|| u64::from_le_bytes(buffer))
}

/// Write eight bytes.
fn write_u64(address: usize, value: u64) -> bool {
    // SAFETY: callers only patch fields of their live native command.
    unsafe { crate::image::write(address, &value.to_le_bytes()) }
}

/// Apply `patches` around `f`, restoring every original field afterward.
///
/// Returns `None` when any field cannot be read, written, or restored; the
/// fields already written are restored before returning.
pub(crate) fn with_range<T>(patches: &[(usize, u64)], f: impl FnOnce() -> T) -> Option<T> {
    let originals = patches
        .iter()
        .map(|(address, _)| read_u64(*address))
        .collect::<Option<Vec<_>>>()?;
    for (index, &(address, value)) in patches.iter().enumerate() {
        if !write_u64(address, value) {
            for ((address, _), original) in patches[..=index].iter().zip(&originals) {
                let _ = write_u64(*address, *original);
            }
            return None;
        }
    }
    let value = f();
    let restored = patches
        .iter()
        .zip(&originals)
        .all(|((address, _), original)| write_u64(*address, *original));
    restored.then_some(value)
}

#[cfg(test)]
mod tests {
    use super::{RANGE_END, RANGE_START, with_range};

    #[test]
    fn the_range_slots_are_the_apps() {
        assert_eq!(RANGE_START, 0x78);
        assert_eq!(RANGE_END, 0xd0);
    }

    #[test]
    fn an_unreadable_patch_is_refused_without_running_the_call() {
        let mut ran = false;
        let result = with_range(&[(1, 2)], || {
            ran = true;
        });
        assert!(result.is_none());
        assert!(!ran);
    }
}
