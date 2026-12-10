//! The IME action surface: what pressing Enter (or the keyboard's action key) means for a field,
//! mirroring Compose's `ImeAction` and `KeyboardActions`.
//!
//! `KeyboardOptions.keyboardType` has no counterpart here yet: winia does not open a soft keyboard,
//! so a keyboard-type request would be a parameter nothing reads. The action half is wired — it is
//! what the Enter key and the IME action report go through.

use std::sync::Arc;

/// Compose's `ImeAction`: the label/behaviour of the IME's action key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImeAction {
    /// No action specified: a single-line field swallows Enter, a multi-line one inserts a newline.
    #[default]
    Default,
    /// The action is disabled; Enter never fires a callback.
    None,
    Go,
    Search,
    Send,
    Previous,
    Next,
    Done,
}

impl ImeAction {
    /// Whether pressing the action key should run a callback instead of editing the text.
    ///
    /// `Default` and `None` keep the editing behaviour (Compose's `ImeAction.Default` searches for
    /// the first available action and `None` disables it), everything else fires.
    pub fn fires_a_callback(self) -> bool {
        !matches!(self, ImeAction::Default | ImeAction::None)
    }
}

/// Compose's `KeyboardType`: the soft-keyboard flavour a field asks for. Winia never opens a
/// soft keyboard, so today this is API surface + stored state only (the platform IME may
/// consume it later); it sits beside `ImeAction` like Compose's `KeyboardOptions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum KeyboardType {
    /// A normal text field (Compose's default).
    #[default]
    Text,
    /// ASCII text only.
    Ascii,
    /// Numeric input (digits and phone-pad symbols).
    Number,
    /// Telephone number input.
    Phone,
    /// URI input.
    Uri,
    /// Email address input.
    Email,
    /// Password input (obscured entry).
    Password,
    /// Decimal number input.
    Decimal,
    /// Search-like input.
    Search,
    /// Numeric password input.
    NumberPassword,
    /// Postal address input.
    PostalAddress,
    /// No type specified (the platform default applies).
    Unspecified,
}

/// Compose's `KeyboardActions`: one optional callback per action.
#[derive(Clone, Default)]
pub struct KeyboardActions {
    pub(crate) on_done: Option<Arc<dyn Fn() + Send + Sync>>,
    pub(crate) on_go: Option<Arc<dyn Fn() + Send + Sync>>,
    pub(crate) on_next: Option<Arc<dyn Fn() + Send + Sync>>,
    pub(crate) on_previous: Option<Arc<dyn Fn() + Send + Sync>>,
    pub(crate) on_search: Option<Arc<dyn Fn() + Send + Sync>>,
    pub(crate) on_send: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl KeyboardActions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_done(mut self, f: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_done = Some(Arc::new(f));
        self
    }

    pub fn on_go(mut self, f: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_go = Some(Arc::new(f));
        self
    }

    pub fn on_next(mut self, f: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_next = Some(Arc::new(f));
        self
    }

    pub fn on_previous(mut self, f: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_previous = Some(Arc::new(f));
        self
    }

    pub fn on_search(mut self, f: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_search = Some(Arc::new(f));
        self
    }

    pub fn on_send(mut self, f: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_send = Some(Arc::new(f));
        self
    }

    /// The handler for `action`, if the caller set one.
    pub(crate) fn handler_for(&self, action: ImeAction) -> Option<&Arc<dyn Fn() + Send + Sync>> {
        match action {
            ImeAction::Done => self.on_done.as_ref(),
            ImeAction::Go => self.on_go.as_ref(),
            ImeAction::Next => self.on_next.as_ref(),
            ImeAction::Previous => self.on_previous.as_ref(),
            ImeAction::Search => self.on_search.as_ref(),
            ImeAction::Send => self.on_send.as_ref(),
            ImeAction::Default | ImeAction::None => None,
        }
    }

    /// Whether any handler is set — declared to the container group, because a closure's identity
    /// cannot be a parameter.
    pub(crate) fn any_set(&self) -> bool {
        self.on_done.is_some()
            || self.on_go.is_some()
            || self.on_next.is_some()
            || self.on_previous.is_some()
            || self.on_search.is_some()
            || self.on_send.is_some()
    }
}
