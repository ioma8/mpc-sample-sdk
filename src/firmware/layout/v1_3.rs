//! MPC Sample 1.3.0.12 object layouts.

/// `[page + 0x178]` is the Sample page's binding.
pub(crate) const SCREEN_BINDING: usize = 0x178;
/// `[page + 0x180]` is the page's selection connector.
pub(crate) const SCREEN_SELECTION: usize = 0x180;
/// `[page + 0x168]` is the page's chop binding.
pub(crate) const SCREEN_CHOP_BINDING: usize = 0x168;
/// `[screen + 0x1ee0]` is the 1.3 chop-mode view.
pub(crate) const CHOP_VIEW: usize = 0x1ee0;
/// `[state + 0x22e8]` is the layer list.
pub(crate) const STATE_LAYERS: usize = 0x22e8;
/// `[state + 0x2310]` is the program object.
pub(crate) const STATE_PROGRAM: usize = 0x2310;
/// `[program + 0x2808]` is the first pad state.
pub(crate) const PAD_STATES: usize = 0x2808;
/// `[surface + 0x2808]` and `[surface + 0x2810]` bound the pad table.
pub(crate) const SURFACE_PADS: (usize, usize) = (0x2808, 0x2810);
/// `[surface + 0x2da8]` is the DATA encoder's embedded object.
pub(crate) const DATA_TARGET: usize = 0x2da8;
/// The `paint` slot in a screen vtable.
pub(crate) const VTABLE_SLOT_PAINT: usize = 27;
/// The `keyPressed` slot in a text editor vtable.
pub(crate) const VTABLE_SLOT_KEY_PRESSED: usize = 28;
