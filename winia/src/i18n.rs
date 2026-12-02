//! Compatibility re-export.
//!
//! The resource system moved to [`crate::res`] so that text, images and fonts share one qualifier
//! chain (`docs/resources.md`). This module keeps the old import path working for one release; new
//! code should use `res::*`.

pub use crate::res::*;
