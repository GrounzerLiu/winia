//! The application's locale, as Android reports it.
//!
//! `Configuration` carries two-character language and region codes and nothing else: no script subtag.
//! That is enough to pick `values-zh/` vs `values-pt-BR/`, and not enough to tell `zh-Hans` from
//! `zh-Hant` — the i18n design documents that limit rather than guessing.

use winit::platform::android::activity::AndroidApp;

use crate::i18n::LanguageIdentifier;

/// The tag Android currently resolves for this app, if it reports one.
pub(crate) fn current(app: &AndroidApp) -> Option<LanguageIdentifier> {
    let config = app.config();
    let language = config.language()?;
    let tag = match config.country() {
        Some(country) => format!("{language}-{country}"),
        None => language,
    };
    crate::i18n::parse_tag_for_platform(&tag)
}
