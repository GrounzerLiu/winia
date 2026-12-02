//! The asset-backed path, end to end: a `res/strings/<qualifier>/strings.ftl` file listed in the
//! asset manifest reaches the message store through the real `AssetBundle`, and the fallback chain
//! works across the files.

use std::path::{Path, PathBuf};

use winia::res;
use winia::runtime::composer::Composer;

/// A throwaway asset root. The manifest leaves `sha256` and `bytes` out on purpose: verification is
/// the asset layer's own contract (tested there), and what this test proves is the routing from a
/// qualifier directory to a rendered string.
fn asset_root() -> PathBuf {
    let root = std::env::temp_dir().join(format!("winia-i18n-assets-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    write(
        &root,
        "res/strings/strings.ftl",
        "greeting = Hello\ndefault-only = Fallback\n",
    );
    write(&root, "res/strings/zh/strings.ftl", "greeting = 你好\n");
    write(
        &root,
        "res/strings/dark/strings.ftl",
        "dark-only = Good evening\n",
    );
    // Images and fonts share the same chain; only the type directory differs.
    write(&root, "res/images/logo.png", "default");
    write(&root, "res/images/dark/logo.png", "dark");
    write(&root, "res/fonts/Inter.otf", "font");
    write(&root, "res/files/notice.txt", "default notice");
    write(&root, "res/files/zh/notice.txt", "默认公告");
    write(
        &root,
        "assets.manifest.json",
        r#"{ "files": [
            { "path": "res/strings/strings.ftl", "packaged": "res/strings/strings.ftl" },
            { "path": "res/strings/zh/strings.ftl", "packaged": "res/strings/zh/strings.ftl" },
            { "path": "res/strings/dark/strings.ftl", "packaged": "res/strings/dark/strings.ftl" },
            { "path": "res/images/logo.png", "packaged": "res/images/logo.png" },
            { "path": "res/images/dark/logo.png", "packaged": "res/images/dark/logo.png" },
            { "path": "res/fonts/Inter.otf", "packaged": "res/fonts/Inter.otf" },
            { "path": "res/files/notice.txt", "packaged": "res/files/notice.txt" },
            { "path": "res/files/zh/notice.txt", "packaged": "res/files/zh/notice.txt" }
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

    res::set_locales(vec![res::parse_locale("zh-CN").expect("zh-CN is a locale")]);
    let mut composer = Composer::new();
    let mut rendered = String::new();
    composer.compose(|ctx| {
        rendered = res::string(ctx, "greeting");
    });
    assert_eq!(
        rendered, "你好",
        "the qualifier directory supplies the language"
    );

    let mut fallback = String::new();
    composer.compose(|ctx| {
        fallback = res::string(ctx, "default-only");
    });
    assert_eq!(
        fallback, "Fallback",
        "a key the language file lacks falls through to res/strings/strings.ftl"
    );

    let mut framework = String::new();
    composer.compose(|ctx| {
        framework = res::string(ctx, "winia-date-picker-ok");
    });
    assert_eq!(
        framework, "OK",
        "the framework bundle is the last step of the same chain"
    );

    // The dark qualifier goes through the same matcher: `res/strings/dark/` applies only after
    // `set_dark(true)`, and it outranks `res/strings/`.
    res::set_dark(true);
    let mut dark = String::new();
    composer.compose(|ctx| {
        dark = res::string(ctx, "dark-only");
    });
    assert_eq!(
        dark, "Good evening",
        "res/strings/dark supplies a key the locale files lack"
    );

    let mut day_again = String::new();
    res::set_dark(false);
    composer.compose(|ctx| {
        day_again = res::string(ctx, "greeting");
    });
    assert_eq!(
        day_again, "你好",
        "turning night off keeps the locale answer intact"
    );

    // Editing the file and calling `reload` is the whole hot-reload contract: the next lookup
    // re-reads the asset root instead of answering from the parsed bundle.
    write(
        &root,
        "res/strings/strings.ftl",
        "greeting = Hello\ndefault-only = Fallback\nlate = Late\n",
    );
    res::reload();
    let mut late = String::new();
    composer.compose(|ctx| {
        late = res::string(ctx, "late");
    });
    assert_eq!(late, "Late", "a reload picks up an edited file");

    // One resolver serves every type: the qualifier directory is chosen the same way, and only the
    // type directory differs.
    res::set_dark(true);
    assert_eq!(
        res::resource_path(res::ResourceKind::Images, "logo.png"),
        "res/images/dark/logo.png",
        "dark mode selects the dark image"
    );
    assert_eq!(
        res::resource_path(res::ResourceKind::Fonts, "Inter.otf"),
        "res/fonts/Inter.otf",
        "a font with no dark variant falls through to the unqualified file"
    );
    res::set_dark(false);
    assert_eq!(
        res::resource_path(res::ResourceKind::Images, "logo.png"),
        "res/images/logo.png"
    );
    assert_eq!(
        res::resource_path(res::ResourceKind::Images, "missing.png"),
        "missing.png",
        "a name nothing backs comes back unchanged, so the caller's own path still loads"
    );

    // Raw bytes go through the same chain, so an application never spells a qualifier directory out
    // by hand just to read a data file.
    let notice = res::bytes("notice.txt").expect("the raw file loads");
    assert_eq!(String::from_utf8_lossy(&notice), "默认公告");

    let _ = std::fs::remove_dir_all(&root);
}
