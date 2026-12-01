//! Internationalization: a reactive configuration plus Fluent-backed message lookup.
//!
//! The design is `docs/i18n.md`. In short: the framework owns the *surface* (a configuration the
//! composition reads, and three lookup functions that return `String`), while Project Fluent owns the
//! message format and the CLDR plural rules. Fluent types never appear in a public signature.

mod locale;
mod store;

#[cfg(test)]
mod tests;

use std::sync::{Arc, LazyLock};

use fluent_bundle::FluentArgs;

use crate::layout::LayoutDirection;
use crate::runtime::composer::ComposeCtx;
use crate::runtime::composition_local::CompositionLocal;
use crate::runtime::state::State;

pub use unic_langid::LanguageIdentifier;

/// The locales this composition renders in, most preferred first.
///
/// Empty means "nothing is known", which resolves messages from `values/strings.ftl` and then from the
/// framework's own bundle.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Configuration {
    pub locales: Vec<LanguageIdentifier>,
    /// Whether `-night` qualified resources apply.
    ///
    /// Explicit rather than derived from the theme: the theme resolves per window, while this store is
    /// process-wide, so deriving one from the other would leave two windows with different themes
    /// sharing one answer. An application that follows its theme sets this where it sets the theme.
    pub night: bool,
}

impl Configuration {
    /// The writing direction the preferred locale implies.
    ///
    /// Derived rather than stored: [`crate::layout::direction`] is the ambient direction the layout
    /// reads, and keeping a second copy here would let the two disagree.
    pub fn direction(&self) -> LayoutDirection {
        self.locales
            .first()
            .map(locale::direction_of)
            .unwrap_or(LayoutDirection::Ltr)
    }
}

static GLOBAL: LazyLock<State<Arc<Configuration>>> =
    LazyLock::new(|| State::new(Arc::new(detect())));

static LOCAL: LazyLock<CompositionLocal<Option<Arc<State<Arc<Configuration>>>>>> =
    LazyLock::new(|| CompositionLocal::new_static(|| None));

/// Bumped by [`reload`]. Every reader subscribes to it, so a reload repaints the text it changed
/// instead of waiting for the next unrelated recomposition.
static REVISION: LazyLock<State<u64>> = LazyLock::new(|| State::new(0));

/// The configuration visible to this composition.
///
/// Reactive: reading this subscribes the caller, and [`set_locales`] (or a change to a scoped state)
/// re-runs it. Deliberately not a static local — the desktop has no Activity recreate to force a
/// repaint, so the value has to invalidate its readers itself.
pub fn configuration(_ctx: &ComposeCtx) -> Arc<Configuration> {
    // The subscription that makes `reload` visible: the value never changes, but reading it re-runs
    // this composable when a reload bumps it.
    let _ = REVISION.get();
    match LOCAL.try_current().flatten() {
        Some(scoped) => scoped.get(),
        None => GLOBAL.get(),
    }
}

/// Render `content` with `state` as the configuration its subtree reads.
///
/// The window provides the application-wide state this way; a test or a preview can provide its own
/// without touching the global one.
pub fn with_configuration<R>(
    state: Arc<State<Arc<Configuration>>>,
    content: impl FnOnce() -> R,
) -> R {
    LOCAL.provides(Some(state), content)
}

/// Re-read every message source on its next lookup.
///
/// Called after editing a `.ftl` file: the parsed bundles are dropped per thread, and the asset
/// bundle is read from disk again. Nothing recomposes on its own — a live reload hook calls this and
/// then invalidates what shows the text, which for a debug build is the frame it is about to draw.
pub fn reload() {
    store::reload();
    REVISION.set(REVISION.get().wrapping_add(1));
}

/// Switch the process-wide night qualifier; every reader recomposes.
pub fn set_night(night: bool) {
    if GLOBAL.get().night == night {
        return;
    }
    let mut next = (*GLOBAL.get()).clone();
    next.night = night;
    GLOBAL.set(Arc::new(next));
}

/// Replace the process-wide locales; every reader recomposes.
pub fn set_locales(locales: Vec<LanguageIdentifier>) {
    let mut next = (*GLOBAL.get()).clone();
    next.locales = locales;
    GLOBAL.set(Arc::new(next));
}

/// Install FTL `source` as the messages for `tag`, replacing anything installed before.
///
/// Returns whether the source parses, so a build step that generates FTL can fail loudly instead of
/// rendering raw keys. This is the path for translations embedded in the binary; `values-*/strings.ftl`
/// in the asset bundle is the alternative, and both feed the same store.
pub fn install_messages(tag: &str, source: &str) -> bool {
    store::install(tag, source)
}

/// Parse a tag such as `"zh-Hans-CN"` into the locale type [`set_locales`] takes.
pub fn parse_locale(tag: &str) -> Option<LanguageIdentifier> {
    locale::parse_tag(tag)
}

/// Parse a platform-reported tag into the locale type the public API uses.
///
/// Exposed for the platform layer, which reads its own configuration; applications use
/// [`set_locales`] with a parsed value instead.
pub fn parse_tag_for_platform(tag: &str) -> Option<LanguageIdentifier> {
    locale::parse_tag(tag)
}

/// The process-wide locales, most preferred first.
pub fn locales() -> Vec<LanguageIdentifier> {
    GLOBAL.get().locales.clone()
}

/// The message for `key` in the active configuration.
///
/// A key nothing defines renders as itself, so the omission is visible instead of silent.
pub fn string_resource(ctx: &ComposeCtx, key: &str) -> String {
    resolve(ctx, key, None)
}

/// [`string_resource`] with `{ $name }` placeholders filled from `args`.
pub fn string_resource_args(ctx: &ComposeCtx, key: &str, args: &[(&str, &str)]) -> String {
    let mut fluent_args = FluentArgs::new();
    for (name, value) in args {
        fluent_args.set(*name, *value);
    }
    resolve(ctx, key, Some(&fluent_args))
}

/// The plural form of `key` for `count`.
///
/// The FTL message selects with `{ $count -> [one] … [other] … }`; the categories are CLDR's, per
/// locale, which is the part worth not hand-rolling.
pub fn plural_resource(ctx: &ComposeCtx, key: &str, count: u64) -> String {
    let mut args = FluentArgs::new();
    args.set("count", count as i64);
    resolve(ctx, key, Some(&args))
}

fn resolve(ctx: &ComposeCtx, key: &str, args: Option<&FluentArgs>) -> String {
    let configuration = configuration(ctx);
    match store::with(|store| store.text(&configuration.locales, configuration.night, key, args)) {
        Some(text) => text,
        None => {
            if cfg!(debug_assertions) {
                store::with(|store| store.warn_missing(key));
            }
            key.to_owned()
        }
    }
}

/// The platform's locale, where the process can know it without an activity.
fn detect() -> Configuration {
    #[cfg(not(target_os = "android"))]
    {
        let locales = sys_locale::get_locale()
            .and_then(|tag| locale::parse_tag(&tag))
            .into_iter()
            .collect();
        Configuration {
            locales,
            night: false,
        }
    }
    #[cfg(target_os = "android")]
    {
        // Android's answer lives on the activity (`AndroidApp::config`), so the application layer
        // installs it with `set_locales` once the activity exists.
        Configuration::default()
    }
}
