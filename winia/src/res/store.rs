//! The Fluent-backed message store.
//!
//! One process-wide store: bundles load lazily per qualifier, the framework's own bundle is always
//! present, and a lookup walks the application bundles before falling back to the framework one.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use fluent_bundle::{FluentArgs, FluentBundle, FluentResource};
use parking_lot::Mutex;
use unic_langid::LanguageIdentifier;

use super::locale::{self, DEFAULT_TAG};

const FRAMEWORK_FTL: &str = include_str!("framework.ftl");
const FRAMEWORK_LOCALE: &str = "en";

/// FTL installed at runtime by the application, keyed by qualifier (`""` is the default locale).
///
/// Global and `Sync` because installation happens once, on whatever thread starts the app, while the
/// parsed bundles stay thread-local. `EPOCH` lets each thread notice an installation it has not seen.
static MESSAGES: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Install `source` as the FTL for `tag`, replacing anything installed before.
///
/// Returns whether the source parses. A caller that ships translations inside the binary uses this
/// instead of the asset bundle; the two share the same cache, so a later lookup picks either up.
pub(crate) fn install(tag: &str, source: &str) -> bool {
    if FluentResource::try_new(source.to_owned()).is_err() {
        return false;
    }
    MESSAGES.lock().insert(tag.to_owned(), source.to_owned());
    EPOCH.fetch_add(1, std::sync::atomic::Ordering::Release);
    true
}

/// Drop every thread's parsed bundles so the next lookup re-reads its source.
///
/// This is what makes editing a `.ftl` file take effect without a restart: the asset bundle reads
/// from disk on every load, so an epoch bump is enough. Installed sources are re-parsed from the text
/// they were installed with, which is the same answer unless the caller re-installed.
pub(crate) fn reload() {
    EPOCH.fetch_add(1, std::sync::atomic::Ordering::Release);
}

fn installed(tag: &str) -> Option<String> {
    MESSAGES.lock().get(tag).cloned()
}

fn epoch() -> u64 {
    EPOCH.load(std::sync::atomic::Ordering::Acquire)
}

thread_local! {
    /// One store per thread, because `FluentBundle` is not `Send`: it carries the resolver's
    /// memoizer behind interior mutability. Messages are immutable once parsed, so a per-thread
    /// cache is correct — it costs one parse per thread and keeps lookups lock-free.
    static STORE: MessageStore = MessageStore::new();
}

/// Run `f` against this thread's store.
pub(crate) fn with<R>(f: impl FnOnce(&MessageStore) -> R) -> R {
    STORE.with(f)
}

pub(crate) struct MessageStore {
    inner: Mutex<Inner>,
}

struct Inner {
    /// Qualifier -> parsed bundle, or `None` when that qualifier has no file. The `None` matters: it
    /// records "asked and absent" so a missing locale is not re-read from the asset bundle every frame.
    bundles: HashMap<String, Option<FluentBundle<FluentResource>>>,
    framework: FluentBundle<FluentResource>,
    warned: HashSet<String>,
    /// The installation epoch the cache was built against; a newer one drops the cached bundles.
    epoch: u64,
}

impl MessageStore {
    fn new() -> Self {
        let mut framework = FluentBundle::new(vec![
            FRAMEWORK_LOCALE
                .parse()
                .expect("the framework locale is a literal"),
        ]);
        // Isolating marks are for bidirectional text embedding; a plain UI string does not want the
        // invisible Unicode marks they add.
        framework.set_use_isolating(false);
        match FluentResource::try_new(FRAMEWORK_FTL.to_owned()) {
            Ok(resource) => {
                let _ = framework.add_resource(resource);
            }
            Err((_, errors)) => {
                // A broken framework bundle means built-in components render raw keys; say so once,
                // at startup, rather than leaving it to look like a translation gap.
                log::error!("[i18n] the framework bundle does not parse: {errors:?}");
            }
        }
        Self {
            inner: Mutex::new(Inner {
                bundles: HashMap::new(),
                framework,
                warned: HashSet::new(),
                epoch: epoch(),
            }),
        }
    }

    /// The message for `key`, or `None` when nothing in the chain defines it.
    pub(crate) fn text(
        &self,
        locales: &[LanguageIdentifier],
        dark: bool,
        key: &str,
        args: Option<&FluentArgs>,
    ) -> Option<String> {
        let mut inner = self.inner.lock();
        // An application installed or replaced messages since this thread last looked; the parsed
        // bundles it cached are stale.
        let current = epoch();
        if inner.epoch != current {
            inner.bundles.clear();
            inner.epoch = current;
        }
        for locale in locales {
            for tag in locale::qualifiers(locale, dark) {
                if let Some(text) = Self::lookup(&mut inner, &tag, key, args) {
                    return Some(text);
                }
            }
        }
        // Dark-qualified defaults outrank plain defaults, and a locale-less chain still has both:
        // this is what makes `res/strings/dark/` work for an application that never set a locale.
        if dark && let Some(text) = Self::lookup(&mut inner, "dark", key, args) {
            return Some(text);
        }
        if let Some(text) = Self::lookup(&mut inner, DEFAULT_TAG, key, args) {
            return Some(text);
        }
        format_key(&inner.framework, key, args)
    }

    /// Remember that `key` is missing so the warning is printed once, not once per frame.
    pub(crate) fn warn_missing(&self, key: &str) {
        let mut inner = self.inner.lock();
        if inner.warned.insert(key.to_owned()) {
            log::warn!("[i18n] no message for key `{key}`; rendering the key");
        }
    }

    /// Install a bundle for `tag` from FTL source. Test-only: the production path reads the asset
    /// bundle, and a test must not need a filesystem to exercise fallback and plurals.
    #[cfg(test)]
    pub(crate) fn install_for_test(&self, tag: &str, source: &str) {
        let resource = FluentResource::try_new(source.to_owned()).expect("the test FTL parses");
        // Same parser as production: a qualifier such as `dark` carries no language, and
        // `LanguageIdentifier` would reject it as a tag.
        let locale = locale::language_of_qualifier(tag).expect("the test tag parses");
        let mut bundle = FluentBundle::new(vec![locale]);
        bundle.set_use_isolating(false);
        bundle.add_resource(resource).expect("the test FTL loads");
        self.inner
            .lock()
            .bundles
            .insert(tag.to_owned(), Some(bundle));
    }

    fn lookup(
        inner: &mut Inner,
        tag: &str,
        key: &str,
        args: Option<&FluentArgs>,
    ) -> Option<String> {
        if !inner.bundles.contains_key(tag) {
            let loaded = load_bundle(tag);
            inner.bundles.insert(tag.to_owned(), loaded);
        }
        let bundle = inner.bundles.get(tag)?.as_ref()?;
        format_key(bundle, key, args)
    }
}

fn format_key(
    bundle: &FluentBundle<FluentResource>,
    key: &str,
    args: Option<&FluentArgs>,
) -> Option<String> {
    let message = bundle.get_message(key)?;
    let pattern = message.value()?;
    let mut errors = Vec::new();
    let text = bundle.format_pattern(pattern, args, &mut errors);
    if !errors.is_empty() {
        log::warn!("[i18n] formatting `{key}` reported {errors:?}");
    }
    Some(text.into_owned())
}

fn load_bundle(tag: &str) -> Option<FluentBundle<FluentResource>> {
    if let Some(source) = installed(tag) {
        return parse_bundle(tag, source);
    }
    // The type is a directory and the qualifier is one directory level below it, so a qualifier
    // string such as `zh-Hant-TW-dark` stays one segment however many dimensions it combines.
    let path = if tag == DEFAULT_TAG {
        "res/strings/strings.ftl".to_owned()
    } else {
        format!("res/strings/{tag}/strings.ftl")
    };
    let source = String::from_utf8(crate::assets::load(&path)?).ok()?;
    parse_bundle(tag, source)
}

fn parse_bundle(tag: &str, source: String) -> Option<FluentBundle<FluentResource>> {
    let resource = FluentResource::try_new(source).ok()?;
    let locale = locale::language_of_qualifier(tag)?;
    let mut bundle = FluentBundle::new(vec![locale]);
    bundle.set_use_isolating(false);
    bundle.add_resource(resource).ok()?;
    Some(bundle)
}
