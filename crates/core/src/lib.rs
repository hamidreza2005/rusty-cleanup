//! Everything Rusty Cleanup does that is not drawing: scanning, deleting,
//! suggestions, snapshots and duplicate search. No UI dependency, and
//! OS-specific code lives only in [`platform`].

pub mod delete;
pub mod drives;
pub mod dupes;
pub mod format;
pub mod history;
pub mod limits;
pub mod marks;
pub mod platform;
pub mod rules;
pub mod scan;
pub mod snapshot;
pub mod tree;
pub mod treemap;

pub use tree::{NodeId, Tree};
