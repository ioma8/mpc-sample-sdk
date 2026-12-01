//! Object layouts and vtable slots, one table per build.
//!
//! `firmware/v1_*.rs` answers "which address"; this module answers "which field
//! of that object" and "which vtable slot".  A layout entry has no instruction
//! word to fingerprint, so the golden test below and the live probes remain the
//! evidence.  Modules refer to these names instead of branching on the profile.

#[cfg(feature = "fw-1-3")]
mod v1_3;
#[cfg(feature = "fw-1-4")]
mod v1_4;

#[cfg(feature = "fw-1-3")]
pub(crate) use v1_3::*;
#[cfg(feature = "fw-1-4")]
pub(crate) use v1_4::*;

#[cfg(test)]
mod tests {
    #[cfg(feature = "fw-1-3")]
    const EXPECTED: &[(usize, usize)] = &[
        (0x178, 0x180),
        (0x22e8, 0x2310),
        (0x2808, 0x2810),
    ];
    #[cfg(feature = "fw-1-4")]
    const EXPECTED: &[(usize, usize)] = &[
        (0x1b8, 0x1c0),
        (0x23a8, 0x23d0),
        (0x28b0, 0x28b8),
    ];

    /// The profile's layout is pinned here so copying one table into the other
    /// fails a test instead of silently reading the wrong field.
    #[test]
    fn the_layout_is_the_profile() {
        let actual = [
            (super::SCREEN_BINDING, super::SCREEN_SELECTION),
            (super::STATE_LAYERS, super::STATE_PROGRAM),
            super::SURFACE_PADS,
        ];
        assert_eq!(actual, EXPECTED);
        assert_eq!(super::VTABLE_SLOT_PAINT, 27);
        assert_eq!(super::VTABLE_SLOT_KEY_PRESSED, 28);
        assert_eq!(super::DATA_TARGET, 0x2da8);
    }
}
