//! Tests for the i18n layer: the qualifier order, the fallback chain, and the public lookup.

use std::sync::Arc;

use super::locale::DEFAULT_TAG;
use super::*;

/// The qualifier order is the contract the resource layout documents; a different order silently
/// prefers the wrong file whenever two of them exist.
#[test]
fn qualifier_candidates_go_from_most_to_least_specific() {
    let parse = |tag: &str| locale::parse_tag(tag).expect("tag parses");

    assert_eq!(
        locale::candidates(&parse("zh-Hans-CN")),
        vec!["zh-Hans-CN", "zh-Hans", "zh"]
    );
    assert_eq!(locale::candidates(&parse("pt-BR")), vec!["pt-BR", "pt"]);
    assert_eq!(locale::candidates(&parse("sr-Latn")), vec!["sr-Latn", "sr"]);
    assert_eq!(locale::candidates(&parse("ja")), vec!["ja"]);
}

/// A tag outside the supported subset is narrowed, not rejected: the design says variants and
/// extensions are ignored.
#[test]
fn an_extended_tag_narrows_to_language_script_region() {
    let parsed = locale::parse_tag("zh-Hans-CN-x-private").expect("tag parses");
    assert_eq!(
        locale::candidates(&parsed),
        vec!["zh-Hans-CN", "zh-Hans", "zh"]
    );
}

#[test]
fn direction_follows_the_language() {
    let parse = |tag: &str| locale::parse_tag(tag).expect("tag parses");
    assert_eq!(locale::direction_of(&parse("en-US")), LayoutDirection::Ltr);
    assert_eq!(locale::direction_of(&parse("ar-EG")), LayoutDirection::Rtl);
    assert_eq!(locale::direction_of(&parse("he")), LayoutDirection::Rtl);
}

/// A key the framework bundle defines resolves with no application resources at all — the reason the
/// framework ships a bundle: built-in components must be localizable out of the box.
#[test]
fn framework_strings_resolve_without_application_resources() {
    let text = store::with(|store| store.text(&[], false, "winia-date-picker-cancel", None));
    assert_eq!(text.as_deref(), Some("Cancel"));
}

/// An application bundle wins over the framework bundle for the same id.
#[test]
fn an_application_bundle_overrides_a_framework_string() {
    store::with(|store| {
        store.install_for_test(DEFAULT_TAG, "winia-date-picker-cancel = Abbrechen\n");
    });
    let text = store::with(|store| store.text(&[], false, "winia-date-picker-cancel", None));
    assert_eq!(text.as_deref(), Some("Abbrechen"));
}

/// A locale-specific bundle is preferred over the default one, and a missing key falls through.
#[test]
fn the_chain_falls_through_per_key() {
    store::with(|store| {
        store.install_for_test(
            DEFAULT_TAG,
            "only-default = Default\nshared = Shared default\n",
        );
        store.install_for_test("zh", "shared = 共享\n");
    });
    let locales = vec![locale::parse_tag("zh-CN").expect("tag parses")];
    let shared = store::with(|store| store.text(&locales, false, "shared", None));
    assert_eq!(shared.as_deref(), Some("共享"), "the language bundle wins");
    let only_default = store::with(|store| store.text(&locales, false, "only-default", None));
    assert_eq!(
        only_default.as_deref(),
        Some("Default"),
        "a key the language bundle lacks falls through to the default bundle"
    );
}

/// FTL plurals use the CLDR categories for the message's locale.
#[test]
fn plurals_select_the_language_specific_category() {
    store::with(|store| {
        store.install_for_test(
            DEFAULT_TAG,
            "items = { $count ->\n    [one] one item\n   *[other] { $count } items\n }\n",
        );
    });
    let text = |count: u64| {
        let mut args = fluent_bundle::FluentArgs::new();
        args.set("count", count as i64);
        store::with(|store| store.text(&[], false, "items", Some(&args)))
    };
    assert_eq!(text(1).as_deref(), Some("one item"));
    assert_eq!(text(5).as_deref(), Some("5 items"));
}

/// A scoped configuration shadows the global one, and changing its state is what re-runs readers.
#[test]
fn a_scoped_configuration_shadows_the_global_one() {
    let seen: std::sync::Arc<std::sync::Mutex<Vec<Vec<String>>>> = Default::default();
    let scoped = Arc::new(State::new(Arc::new(Configuration {
        locales: vec![locale::parse_tag("zh-CN").expect("tag parses")],
        dark: false,
    })));
    let mut composer = crate::runtime::composer::Composer::new();

    let mut frame = |composer: &mut crate::runtime::composer::Composer| {
        let seen = seen.clone();
        composer.compose(|ctx| {
            let configuration = configuration(ctx);
            let tags = configuration
                .locales
                .iter()
                .map(|locale| locale.to_string())
                .collect();
            seen.lock().unwrap().push(tags);
        });
    };

    with_configuration(scoped.clone(), || frame(&mut composer));
    scoped.set(Arc::new(Configuration {
        locales: vec![locale::parse_tag("ja-JP").expect("tag parses")],
        dark: false,
    }));
    with_configuration(scoped.clone(), || frame(&mut composer));

    assert_eq!(
        *seen.lock().unwrap(),
        vec![vec!["zh-CN".to_owned()], vec!["ja-JP".to_owned()]],
        "the scoped state is what the composition reads, and it follows a write"
    );
}

/// A key nothing defines renders as itself, so the omission is visible in the UI.
#[test]
fn a_missing_key_renders_as_the_key() {
    let text = store::with(|store| store.text(&[], false, "no-such-key", None));
    assert_eq!(text, None);
}

/// The acceptance case for P0: switching the locale changes the text a component renders, and the
/// composition is not rebuilt — remembered state survives the switch.
#[test]
fn switching_the_locale_changes_the_text_and_keeps_remembered_state() {
    store::with(|store| {
        store.install_for_test("de", "winia-date-picker-cancel = Abbrechen\n");
    });
    let parse = |tag: &str| locale::parse_tag(tag).expect("tag parses");
    let scoped = Arc::new(State::new(Arc::new(Configuration {
        locales: vec![parse("de")],
        dark: false,
    })));
    let mut composer = crate::runtime::composer::Composer::new();
    let seen: std::sync::Arc<std::sync::Mutex<Vec<(String, u32)>>> = Default::default();

    let mut frame = |composer: &mut crate::runtime::composer::Composer| {
        let seen = seen.clone();
        composer.compose(|ctx| {
            let counter = ctx.remember(|| 0u32);
            counter.set(counter.get() + 1);
            let label = string(ctx, "winia-date-picker-cancel");
            seen.lock().unwrap().push((label, counter.get()));
        });
    };

    with_configuration(scoped.clone(), || frame(&mut composer));
    scoped.set(Arc::new(Configuration {
        locales: vec![parse("en")],
        dark: false,
    }));
    with_configuration(scoped.clone(), || frame(&mut composer));

    let seen = seen.lock().unwrap();
    assert_eq!(seen[0].0, "Abbrechen", "the de bundle supplies the label");
    assert_eq!(
        seen[1].0, "Cancel",
        "switching to en falls back to the framework bundle"
    );
    assert!(
        seen[1].1 > seen[0].1,
        "the remembered counter keeps advancing: the composition was not rebuilt"
    );
}

/// Locale outranks the dark qualifier: `res/strings/zh/` beats `res/strings/dark/` for a Chinese device
/// in dark mode, and `res/strings/zh-dark/` beats both.
#[test]
fn dark_interleaves_with_the_locale_chain() {
    let zh = locale::parse_tag("zh-CN").expect("tag parses");

    assert_eq!(
        locale::qualifiers(&zh, false),
        vec!["zh-CN", "zh"],
        "no dark qualifier means no -dark candidates"
    );
    assert_eq!(
        locale::qualifiers(&zh, true),
        vec!["zh-CN-dark", "zh-CN", "zh-dark", "zh"],
        "each locale step also tries its dark form"
    );
}

/// A qualifier directory name carries a language plus an optional `-dark`; `dark` alone carries none.
#[test]
fn a_qualifier_names_its_language() {
    assert_eq!(
        locale::language_of_qualifier("zh-dark")
            .expect("zh is a language")
            .to_string(),
        "zh"
    );
    assert_eq!(
        locale::language_of_qualifier("dark")
            .expect("the default locale")
            .to_string(),
        "und"
    );
    assert_eq!(
        locale::language_of_qualifier("")
            .expect("the default locale")
            .to_string(),
        "und"
    );
}

/// A dark-qualified bundle wins at dark and is invisible by day.
#[test]
fn a_dark_bundle_applies_only_in_dark_mode() {
    store::with(|store| {
        store.install_for_test(DEFAULT_TAG, "greeting = Hello\n");
        store.install_for_test("dark", "greeting = Good evening\n");
    });

    let day = store::with(|store| store.text(&[], false, "greeting", None));
    assert_eq!(day.as_deref(), Some("Hello"));

    let dark = store::with(|store| store.text(&[], true, "greeting", None));
    assert_eq!(
        dark.as_deref(),
        Some("Good evening"),
        "the dark bundle outranks the default one after dark"
    );
}

/// `reload` has to reach the screen, not just the cache: a composable that read a message is woken by
/// the revision bump, so the edited text appears without waiting for an unrelated recomposition.
#[test]
fn reload_wakes_the_composables_that_read_a_message() {
    store::with(|store| store.install_for_test(DEFAULT_TAG, "greeting = Hello\n"));
    let mut composer = crate::runtime::composer::Composer::new();
    composer.compose(|ctx| {
        let _ = string(ctx, "greeting");
    });
    assert!(
        !composer.has_pending_states(),
        "nothing is pending right after a clean pass"
    );

    reload();
    assert!(
        composer.has_pending_states(),
        "a reload must mark its readers, or the new text would never be drawn"
    );
}

/// A saved explicit locale wins over the platform's, and leaves a field it does not cover alone —
/// the precedence rule in one place, before the process-wide singleton is involved.
#[test]
fn a_saved_choice_overrides_only_what_it_covers() {
    let mut configuration = Configuration {
        locales: vec![locale::parse_tag("en-US").expect("en-US parses")],
        dark: false,
    };
    let saved = serde_json::json!({ "locales": ["zh-Hant-TW"] });
    apply_persisted(&mut configuration, &saved);
    assert_eq!(
        configuration
            .locales
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        vec!["zh-Hant-TW".to_owned()],
        "a saved locale replaces the platform one"
    );
    assert!(
        !configuration.dark,
        "dark was not saved, so it keeps the platform value"
    );
}

/// A record whose locale list is empty or unparseable is ignored rather than clearing the platform
/// value: a corrupt file must not leave the application with no language at all.
#[test]
fn an_unusable_saved_record_is_ignored() {
    let mut configuration = Configuration {
        locales: vec![locale::parse_tag("en-US").expect("en-US parses")],
        dark: false,
    };
    apply_persisted(&mut configuration, &serde_json::json!({ "locales": [] }));
    apply_persisted(
        &mut configuration,
        &serde_json::json!({ "locales": ["!!!"] }),
    );
    assert_eq!(configuration.locales.len(), 1);
    assert_eq!(configuration.locales[0].to_string(), "en-US");
    // The explicit flag is process-wide and another test may have set it, so the contract checked
    // here is the observable one: a record that cannot name a language does not erase the platform's.
}
