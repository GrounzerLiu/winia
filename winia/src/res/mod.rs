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
    /// Whether `-dark` qualified resources apply.
    ///
    /// Explicit rather than derived from the theme: the theme resolves per window, while this store is
    /// process-wide, so deriving one from the other would leave two windows with different themes
    /// sharing one answer. An application that follows its theme sets this where it sets the theme.
    pub dark: bool,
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

/// Whether the application chose the locale itself, as opposed to receiving the platform's.
///
/// Only an explicit choice is persisted and restored: an application that never called
/// [`set_locales`] follows the system when the user changes it, which is what Android's per-app
/// language does and what a stale saved copy would otherwise prevent.
static EXPLICIT_LOCALES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The same distinction for the dark qualifier.
static EXPLICIT_DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The app record's field name inside `app.json`.
const PERSIST_NAME: &str = "configuration";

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

/// The configuration revision: bumped by [`reload`] and by a locale or dark change.
///
/// Anything caching work derived from the configuration — the font collection, for one — keys on
/// this instead of rebuilding every frame.
pub(crate) fn revision() -> u64 {
    REVISION.get()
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

/// The directory a resource type lives under, by kind.
///
/// One qualifier chain serves every kind; only this name differs, which is what keeps a second
/// ordering from appearing the day images or fonts are added.
pub(crate) fn type_directory(kind: ResourceKind) -> &'static str {
    match kind {
        ResourceKind::Strings => "strings",
        ResourceKind::Images => "images",
        ResourceKind::Fonts => "fonts",
        ResourceKind::Files => "files",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceKind {
    Strings,
    Images,
    Fonts,
    Files,
}

/// Resolve `name` for `kind` against the active configuration.
///
/// `res/images/<qualifier>/logo.png` for each qualifier in turn, then `res/images/logo.png`, then the
/// name as given — so a caller that passes a real path keeps working and a missing resource fails at
/// load time with the path the caller wrote.
pub fn resource_path(kind: ResourceKind, name: &str) -> String {
    resource_path_for(kind, name, &GLOBAL.get())
}

pub(crate) fn resource_path_for(
    kind: ResourceKind,
    name: &str,
    configuration: &Configuration,
) -> String {
    let directory = type_directory(kind);
    let try_candidate = |qualifier: &str| {
        let candidate = if qualifier.is_empty() {
            format!("res/{directory}/{name}")
        } else {
            format!("res/{directory}/{qualifier}/{name}")
        };
        crate::assets::exists(&candidate).then_some(candidate)
    };
    for locale in &configuration.locales {
        for qualifier in locale::qualifiers(locale, configuration.dark) {
            if let Some(found) = try_candidate(&qualifier) {
                return found;
            }
        }
    }
    if configuration.dark
        && let Some(found) = try_candidate("dark")
    {
        return found;
    }
    try_candidate("").unwrap_or_else(|| name.to_owned())
}

/// An image resource: `res/images/<qualifier>/<name>`, resolved when the image is built.
///
/// This is Compose's `painterResource`: the caller names the image, the configuration decides which
/// file backs it. A path form exists too — [`crate::components::Image::from_path`] — and it never
/// resolves qualifiers, so "why did this image change?" has exactly one possible answer.
pub fn image(name: impl Into<Arc<str>>) -> crate::components::Image {
    crate::components::Image::from_resource(name)
}

/// Raw bytes of a resource file: `res/files/<qualifier>/<name>`.
///
/// The same resolution as images and fonts, without a loader on top — a caller that wants the bytes
/// (a `.json`, a `.bin`, anything the framework has no reader for) should not have to spell the
/// qualifier directory out by hand.
pub fn bytes(name: &str) -> Option<Vec<u8>> {
    let path = resource_path(ResourceKind::Files, name);
    let density = crate::runtime::density::current_density().density;
    crate::assets::load_at(&path, density)
}

/// Register a font by resource name: `res/fonts/<qualifier>/<name>`.
///
/// The path is resolved when the font collection is built, so a locale or dark change selects a
/// different file; a name that resolves to nothing falls through to the name as given, which keeps
/// a caller passing a real asset path working.
pub fn register_font(family: &str, name: &str) -> Result<(), crate::text::font::FontError> {
    crate::text::font::register_font_resource(family, name)
}

/// Switch the process-wide dark qualifier; every reader recomposes.
/// Switch the process-wide dark qualifier; every reader recomposes.
///
/// This is an explicit choice: it is remembered across runs. An application that follows the system
/// theme should call it whenever the theme changes rather than deriving it inside the store, which
/// is why the store keeps a plain flag (see [`Configuration::dark`]).
pub fn set_dark(dark: bool) {
    EXPLICIT_DARK.store(true, std::sync::atomic::Ordering::Release);
    if GLOBAL.get().dark == dark {
        persist(&GLOBAL.get());
        return;
    }
    let mut next = (*GLOBAL.get()).clone();
    next.dark = dark;
    GLOBAL.set(Arc::new(next.clone()));
    REVISION.set(REVISION.get().wrapping_add(1));
    persist(&next);
}

/// Replace the process-wide locales; every reader recomposes.
/// Replace the process-wide locales; every reader recomposes.
///
/// An explicit choice: it is persisted and restored on the next run, and the platform's locale stops
/// being adopted. Use [`adopt_platform_locales`] for the platform's value itself.
pub fn set_locales(locales: Vec<LanguageIdentifier>) {
    EXPLICIT_LOCALES.store(true, std::sync::atomic::Ordering::Release);
    apply_locales(locales);
}

/// Adopt the locale the platform reports, without treating it as the application's choice.
///
/// The Android layer calls this once the activity exists. Nothing is persisted and no explicit flag
/// is set, so a later system-language change still reaches the application and a saved choice from a
/// previous run is not recorded as something the user picked in-app.
pub(crate) fn adopt_platform_locales(locales: Vec<LanguageIdentifier>) {
    apply_locales(locales);
}

fn apply_locales(locales: Vec<LanguageIdentifier>) {
    let mut next = (*GLOBAL.get()).clone();
    next.locales = locales;
    GLOBAL.set(Arc::new(next.clone()));
    // Anything caching configuration-derived work (the font collection) keys on this.
    REVISION.set(REVISION.get().wrapping_add(1));
    persist(&next);
}

/// Whether the application chose the locales itself rather than receiving the platform's.
pub fn locales_are_explicit() -> bool {
    EXPLICIT_LOCALES.load(std::sync::atomic::Ordering::Acquire)
}

/// Install FTL `source` as the messages for `tag`, replacing anything installed before.
///
/// Returns whether the source parses, so a build step that generates FTL can fail loudly instead of
/// rendering raw keys. This is the path for translations embedded in the binary; `res/strings/*`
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
pub fn string(ctx: &ComposeCtx, key: &str) -> String {
    resolve(ctx, key, None)
}

/// [`string`] with `{ $name }` placeholders filled from `args`.
pub fn string_args(ctx: &ComposeCtx, key: &str, args: &[(&str, &str)]) -> String {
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
pub fn plural(ctx: &ComposeCtx, key: &str, count: u64) -> String {
    let mut args = FluentArgs::new();
    args.set("count", count as i64);
    resolve(ctx, key, Some(&args))
}

fn resolve(ctx: &ComposeCtx, key: &str, args: Option<&FluentArgs>) -> String {
    let configuration = configuration(ctx);
    match store::with(|store| store.text(&configuration.locales, configuration.dark, key, args)) {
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
/// Apply a persisted explicit choice on top of what the platform reports.
///
/// Split out from [`detect`] so the precedence rule is testable without touching the process-wide
/// singleton: a saved value wins for the field it covers, and every field it does not cover keeps
/// the platform answer.
fn apply_persisted(configuration: &mut Configuration, saved: &serde_json::Value) {
    if let Some(tags) = saved.get("locales").and_then(|value| value.as_array()) {
        let locales: Vec<LanguageIdentifier> = tags
            .iter()
            .filter_map(|tag| tag.as_str())
            .filter_map(locale::parse_tag)
            .collect();
        if !locales.is_empty() {
            configuration.locales = locales;
            EXPLICIT_LOCALES.store(true, std::sync::atomic::Ordering::Release);
        }
    }
    if let Some(dark) = saved.get("dark").and_then(|value| value.as_bool()) {
        configuration.dark = dark;
        EXPLICIT_DARK.store(true, std::sync::atomic::Ordering::Release);
    }
}

/// Persist the explicit parts of `configuration`; a no-op with no store configured.
fn persist(configuration: &Configuration) {
    use std::sync::atomic::Ordering;
    let Some(store) = crate::runtime::saveable::persist::store() else {
        return;
    };
    let mut saved = store
        .load_app(PERSIST_NAME)
        .unwrap_or_else(|| serde_json::json!({}));
    let Some(fields) = saved.as_object_mut() else {
        return;
    };
    if EXPLICIT_LOCALES.load(Ordering::Acquire) {
        fields.insert(
            "locales".to_owned(),
            serde_json::json!(
                configuration
                    .locales
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            ),
        );
    }
    if EXPLICIT_DARK.load(Ordering::Acquire) {
        fields.insert("dark".to_owned(), serde_json::json!(configuration.dark));
    }
    store.save_app(PERSIST_NAME, serde_json::Value::Object(fields.clone()));
}

fn detect() -> Configuration {
    // The platform's answer first, then a saved explicit choice on top: an application that never
    // chose follows the system, which is the whole point of persisting only explicit values.
    let detect_platform = || {
        #[cfg(not(target_os = "android"))]
        {
            let locales = sys_locale::get_locale()
                .and_then(|tag| locale::parse_tag(&tag))
                .into_iter()
                .collect();
            Configuration {
                locales,
                dark: false,
            }
        }
        #[cfg(target_os = "android")]
        {
            // Android's answer lives on the activity, so the application layer installs it with
            // `adopt_platform_locales` once the activity exists.
            Configuration::default()
        }
    };
    let mut configuration = detect_platform();
    if let Some(saved) =
        crate::runtime::saveable::persist::store().and_then(|store| store.load_app(PERSIST_NAME))
    {
        apply_persisted(&mut configuration, &saved);
    }
    configuration
}
