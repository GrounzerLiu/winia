//! Selection state shared by the selection components — Compose's
//! `androidx.compose.foundation.selection`.
//!
//! `ToggleableState` is what a checkbox, a switch and a radio button are all made of, and the
//! accessibility layer reads it to publish an AT toggle state. It lived in `ui/checkbox.rs`, which
//! meant `semantics.rs` and `accessibility.rs` had to name a Material 3 checkbox to describe a state
//! that is older and more general than one. It belongs below the components.

/// Three states (mirrors foundation's `ToggleableState`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleableState {
    Off,
    On,
    Indeterminate,
}

impl ToggleableState {
    /// Equivalent of `ToggleableState(checked: Boolean)`
    pub fn from_bool(checked: bool) -> Self {
        if checked { Self::On } else { Self::Off }
    }

    /// Visually "tinted as checked" state: both On and Indeterminate count (for color resolution).
    /// Note this differs from M3 `ToggleableState.isSelected` (On only) — callers that need a
    /// "truly selected" check should use `self == ToggleableState::On`.
    pub fn is_checked(self) -> bool {
        matches!(self, Self::On | Self::Indeterminate)
    }

    pub fn is_indeterminate(self) -> bool {
        self == Self::Indeterminate
    }
}
