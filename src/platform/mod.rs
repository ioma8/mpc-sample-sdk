//! The app's own objects and services.
//!
//! Every module here is a typed view over the loaded firmware.  A module may
//! retain the small state its native service forces it to retain (a recorded
//! surface, an armed plan, a displaced setter), but it does not own feature
//! policy.  A mod composes these views through the [`crate::Mod`] trait or calls
//! them directly from its own feature code.

pub mod clock;
pub(crate) mod command;
pub mod control;
pub(crate) mod descent;
pub mod effect;
pub mod extract;
pub mod lighting;
pub(crate) mod limits;
pub mod pads;
pub mod page;
pub mod paths;
pub mod sample;
pub(crate) mod seed;
pub mod selection;
pub mod slice;
pub mod status;
pub mod text;
pub mod trim;
pub mod wav;
pub(crate) mod writer;
