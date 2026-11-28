//! Viewer state and interaction, independent of the UI toolkit.
//!
//! The GPUI shell only shows the image produced by [`Viewer::compose`] and
//! forwards input in *device pixels*. Everything that decides what is on
//! screen or what an input does lives here, so it can be unit-tested and
//! visually regression tested without a window, and the shell's look can be
//! replaced without touching behaviour.

mod edit;
mod layout;
mod viewer;

pub use edit::{BrushKind, EditSettings, Tool};
pub use layout::{BACKGROUND, GAP, Layout, Rect};
pub use viewer::{Button, Viewer, auto_window};
