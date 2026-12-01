//! Numeric ranges the app and the SDK both accept.
//!
//! These are deliberately outside `descent` and `wav`: both modules validate
//! the same policy, and `wav` must stay free of firmware access so it can be
//! tested on the host.

use core::ops::RangeInclusive;

/// Shortest and longest sample rate the app accepts.
pub(crate) const RATE_RANGE: RangeInclusive<u32> = 8_000..=192_000;
