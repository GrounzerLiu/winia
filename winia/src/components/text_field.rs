//! TextField — text input component (aligned with Jetpack Compose BasicTextField)
//!
//! Reference: the legacy winia v1 text_field implementation + Compose Foundation 1.11.4 source
//! (KeyCommand/KeyMapping/UndoManager semantics)

use crate::components::text::ProvideTextStyle;
use crate::composable;
use crate::modifier::Modifier;
use crate::runtime::composer::ComposeCtx;
use crate::runtime::state::State;
use crate::text::TextStyle;
use crate::text::field::{
    TextFieldColors, TextFieldLabelPosition, TextFieldSlotRole, TextFieldVariant,
};
use crate::theme::WiniaTheme;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

mod colors;
mod edit;
mod field;
mod ime;
mod input;
mod layout;
mod scroll_state;
mod value;

pub(crate) use edit::*;
#[cfg(test)]
pub(crate) use field::*;
pub(crate) use ime::*;
pub(crate) use input::*;
pub(crate) use layout::*;
pub(crate) use value::*;

pub use field::TextField;
pub use ime::{ImeAction, KeyboardActions, KeyboardType};
pub use input::{
    InputTransformation, TextFieldBuffer, all_caps, max_length_reject, max_length_trim,
};
pub use scroll_state::TextFieldScrollState;
pub use value::{TextChange, TextFieldValue};

#[cfg(test)]
mod tests;
