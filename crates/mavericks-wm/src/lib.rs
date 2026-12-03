//! Toolkit-free and Smithay-free window management policy and Option A backdrop
//! helpers for `mavericks-compositor`.

pub mod handoff;
pub mod layout;
pub mod workspaces;

pub use handoff::{BackdropError, OptionABackdrop, parse_hex_rgba};
pub use layout::{FloatingPolicy, LogicalRect};
pub use workspaces::{DEFAULT_WORKSPACE_COUNT, WorkspaceManager};
