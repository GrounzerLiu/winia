//! The asset-backed path, end to end: a `values-<qualifier>/strings.ftl` file listed in the asset
//! manifest reaches the message store through the real `AssetBundle`, and the fallback chain works
//! across the files.

use std::path::{Path, PathBuf};

use winia::i18n;
use winia::runtime::composer::Composer;

/// A throwaway asset root. The manifest leaves `sha256` and `bytes` out on purpose: verification is
/// the asset layer's own contract (tested there), and what this test proves is the routing from a
/// qualifier directory to a rendered string.
fn asset_root() -> PathBuf {
    let root = std::env::temp_dir().join(format!("winia-i18n-assets-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    write(
        &root,
        "values/strings.ftl",
        "greeting = Hello\ndefault-only = Fallback\n",
    );
    write(&root, "values-zh/strings.ftl", "greeting = 你好\n");
    write(
        &root,
        "values-night/strings.ftl",
        "night-only = Good evening\n",
    );
    write(
        &root,
        "assets.manifest.json",
        r#"{ "files": [
            { "path": "values/strings.ftl", "packaged": "values/strings.ftl" },
            { "path": "values-zh/strings.ftl", "packaged": "values-zh/strings.ftl" },
            { "path": "values-night/strings.ftl", "packaged": "values-night/strings.ftl" }
        ] }"#,
    );
    root
}

fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("the asset directory is creatable");
    }
    std::fs::write(path, contents).expect("the asset file is writable");
}

/// One test, one asset root: `init_desktop_default` fills a process-wide `OnceLock`, so a second root
/// in the same binary would silently be ignored.
#[test]
fn asset_backed_messages_reach_the_store() {
    let root = asset_root();
    // SAFETY: this runs before any thread is spawned that reads the environment, and the test binary
    // runs this test alone.
    unsafe { std::env::set_var("WINIA_ASSET_ROOT", &root) };
    winia::assets::init_desktop_default();

    i18n::set_locales(vec![
        i18n::parse_locale("zh-CN").expect("zh-CN is a locale"),
    ]);
    let mut composer = Composer::new();
    let mut rendered = String::new();
    composer.compose(|ctx| {
        rendered = i18n::string_resource(ctx, "greeting");
    });
    assert_eq!(
        rendered, "你好",
        "the qualifier directory supplies the language"
    );

    let mut fallback = String::new();
    composer.compose(|ctx| {
        fallback = i18n::string_resource(ctx, "default-only");
    });
    assert_eq!(
        fallback, "Fallback",
        "a key the language file lacks falls through to values/strings.ftl"
    );

    let mut framework = String::new();
    composer.compose(|ctx| {
        framework = i18n::string_resource(ctx, "winia-date-picker-ok");
    });
    assert_eq!(
        framework, "OK",
        "the framework bundle is the last step of the same chain"
    );

    // A non-locale qualifier goes through the same matcher: `values-night/` applies only after
    // `set_night(true)`, and it outranks `values/`.
    i18n::set_night(true);
    let mut night = String::new();
    composer.compose(|ctx| {
        night = i18n::string_resource(ctx, "night-only");
    });
    assert_eq!(
        night, "Good evening",
        "values-night supplies a key the locale files lack"
    );

    let mut day_again = String::new();
    i18n::set_night(false);
    composer.compose(|ctx| {
        day_again = i18n::string_resource(ctx, "greeting");
    });
    assert_eq!(
        day_again, "你好",
        "turning night off keeps the locale answer intact"
    );

    // Editing the file and calling `reload` is the whole hot-reload contract: the next lookup
    // re-reads the asset root instead of answering from the parsed bundle.
    write(
        &root,
        "values/strings.ftl",
        "greeting = Hello\ndefault-only = Fallback\nlate = Late\n",
    );
    i18n::reload();
    let mut late = String::new();
    composer.compose(|ctx| {
        late = i18n::string_resource(ctx, "late");
    });
    assert_eq!(late, "Late", "a reload picks up an edited file");

    let _ = std::fs::remove_dir_all(&root);
}
