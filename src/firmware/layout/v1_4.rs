//! MPC Sample 1.4.0.8 object layouts.

/// `[page + 0x1b8]` is the Sample page's binding.
pub(crate) const SCREEN_BINDING: usize = 0x1b8;
/// `[page + 0x1c0]` is the page's selection connector.
pub(crate) const SCREEN_SELECTION: usize = 0x1c0;
/// `[page + 0x1a8]` is the page's chop binding.
pub(crate) const SCREEN_CHOP_BINDING: usize = 0x1a8;
/// `[screen + 0x158]` is the 1.4 chop controller.
pub(crate) const CHOP_CONTROLLER: usize = 0x158;
/// `[controller + 0x53]` bit 0 is the chop-mode flag.
pub(crate) const CHOP_FLAG: usize = 0x53;
/// `[state + 0x23a8]` is the layer list.
pub(crate) const STATE_LAYERS: usize = 0x23a8;
/// `[state + 0x23d0]` is the program object.
pub(crate) const STATE_PROGRAM: usize = 0x23d0;
/// `[program + 0x28b0]` is the first pad state.
pub(crate) const PAD_STATES: usize = 0x28b0;
/// `[surface + 0x28b0]` and `[surface + 0x28b8]` bound the pad table.
pub(crate) const SURFACE_PADS: (usize, usize) = (0x28b0, 0x28b8);
/// `[surface + 0x2da8]` is the DATA encoder's embedded object.
pub(crate) const DATA_TARGET: usize = 0x2da8;
/// The `paint` slot in a screen vtable.
pub(crate) const VTABLE_SLOT_PAINT: usize = 27;
/// The `keyPressed` slot in a text editor vtable.
pub(crate) const VTABLE_SLOT_KEY_PRESSED: usize = 28;
