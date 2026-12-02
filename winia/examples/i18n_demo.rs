//! i18n demo — switch the language at runtime and watch text change without losing state.
//!
//! Everything here is the P0 surface: `install_messages` embeds the FTL, `set_locales` switches it,
//! and `string_resource` / `plural_resource` read it. The plural line is the interesting one: the same
//! `{ $count -> … }` message yields "one item" at 1 and "5 items" at 5 in English, "1 个条目" in
//! Chinese, and "Ein Element" / "5 Elemente" in German — the categories are CLDR's, per locale.
//!
//! The counter is there to make a point: switching the language must not rebuild the composition, so
//! the count keeps climbing across switches.
//!
//! Run with: `cargo run -p winia --example i18n_demo`.
//!
//! `WINIA_I18N_DEMO_ASSETS=1` (plus `WINIA_ASSET_ROOT` pointing at a directory with
//! `assets.manifest.json` and `values-*/strings.ftl`) takes the translations from the asset bundle
//! instead of the embedded ones. `WINIA_I18N_DEMO_CYCLE=1` rotates the language every three seconds.

use winia::i18n::{self, plural_resource, string_resource};
use winia::prelude::*;

const ENGLISH: &str = "
greeting = Hello, winia
items = { $count ->
    [one] one item
   *[other] { $count } items
 }
action = Add one
";

const CHINESE: &str = "
greeting = 你好，winia
items = { $count ->
   *[other] { $count } 个条目
 }
action = 加一个
";

const GERMAN: &str = "
greeting = Hallo, winia
items = { $count ->
    [one] ein Element
   *[other] { $count } Elemente
 }
action = Eins hinzufügen
";

pub fn main() {
    // Embedded translations: no asset bundle, no build step. A file-backed application would ship
    // `values-<qualifier>/strings.ftl` instead and install nothing.
    // Two ways to feed the store, both supported. `WINIA_I18N_DEMO_ASSETS=1` takes the translations
    // from `values-<qualifier>/strings.ftl` under `WINIA_ASSET_ROOT`; without it they are embedded,
    // so the demo runs with nothing on disk.
    if std::env::var_os("WINIA_I18N_DEMO_ASSETS").is_none() {
        for (tag, source) in [("en", ENGLISH), ("zh", CHINESE), ("de", GERMAN)] {
            assert!(
                i18n::install_messages(tag, source),
                "the {tag} bundle parses"
            );
        }
    }
    // Keep whatever the platform reported. On Android that is the activity's own locale list,
    // which is what makes this demo start in the device language; English is only the fallback
    // for a platform that reported nothing.
    if i18n::locales().is_empty() {
        i18n::set_locales(vec![i18n::parse_locale("en").expect("en is a locale")]);
    }

    winia::run_app!(|ctx| {
        WiniaTheme::auto(ctx, |ctx| {
            Window::new()
                .size(720.0, 520.0)
                .title("i18n demo")
                .build(ctx, |ctx| {
                    demo_body(ctx);
                });
        });
    });
}

#[composable]
fn demo_body(ctx: &mut ComposeCtx) {
    let count = ctx.remember(|| 1u32);

    // `WINIA_I18N_DEMO_CYCLE=1` rotates the language every two seconds. The buttons are the real
    // interaction; this exists so the demo can be recorded or screenshotted without clicking.
    if std::env::var_os("WINIA_I18N_DEMO_CYCLE").is_some() {
        let counter = count.clone();
        winia::effect::LaunchedEffect::new(()).build(ctx, move |_| {
            let counter = counter.clone();
            async move {
                let tags = ["en", "zh", "de"];
                let mut index = 0usize;
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                    index = (index + 1) % tags.len();
                    if let Some(locale) = i18n::parse_locale(tags[index]) {
                        i18n::set_locales(vec![locale]);
                    }
                    // The counter keeps climbing across switches: nothing was rebuilt.
                    counter.set(counter.get() + 1);
                }
            }
        });
    }

    Column::new()
        .spacing(14.0)
        .modifier(Modifier::new().fill_max_size().padding(24.0))
        .build(ctx, |ctx| {
            Text::new(string_resource(ctx, "greeting"))
                .font_size(26.0)
                .build(ctx);
            Text::new(plural_resource(ctx, "items", count.get() as u64)).build(ctx);

            // The same key the date picker's confirm button uses, so this line also proves the
            // framework's own bundle is in the chain.
            Text::new(format!(
                "framework string: {}",
                string_resource(ctx, "winia-date-picker-ok")
            ))
            .build(ctx);

            Row::new().spacing(8.0).build(ctx, |ctx| {
                for (tag, label) in [("en", "English"), ("zh", "中文"), ("de", "Deutsch")] {
                    ctx.key(tag, |ctx| {
                        Button::filled()
                            .on_click(move || {
                                i18n::set_locales(vec![
                                    i18n::parse_locale(tag).expect("the demo tags are locales"),
                                ]);
                            })
                            .build(ctx, |ctx| {
                                Text::new(label).build(ctx);
                            });
                    });
                }
            });

            let counter = count.clone();
            Button::outlined()
                .on_click(move || counter.set(counter.get() + 1))
                .build(ctx, |ctx| {
                    Text::new(string_resource(ctx, "action")).build(ctx);
                });

            let active = i18n::configuration(ctx)
                .locales
                .iter()
                .map(|locale| locale.to_string())
                .collect::<Vec<_>>()
                .join(",");
            Text::new(format!(
                "active locale: [{active}]   count: {}",
                count.get()
            ))
            .build(ctx);
        });
}
