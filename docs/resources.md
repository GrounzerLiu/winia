# Resources

Status: P0 implemented, P1 partial. `winia/src/res/` holds the configuration, the shared qualifier
chain and the text/image/font entry points; `winia::i18n` is a re-export kept for one release. Images,
fonts and raw `res/files/` access resolve through the same chain (`tests/i18n_assets.rs` pins that), the
message layout is `res/strings/`, the debug placeholder for a missing image is in the paint path, and
`dark` replaced `night` everywhere. P2 is implemented too: an explicit choice is persisted in the
application's own `app.json` and restored on the next run, while a platform-reported value is never
saved.

This is the contract for how winia loads *configuration-selected* files: text, images, fonts, and raw
data. It exists because three words — asset, resource, configuration — were being used without
boundaries, and the resulting API had three different entry points that each resolved paths their own
way.

## 1. Four words, one line each

| Word | Means | Who uses it |
| --- | --- | --- |
| **Bundle** | Where bytes come from: a desktop directory, Android's AssetManager, or memory. | Framework and tests |
| **Asset** | One file inside the bundle, addressed by its **path**. | Advanced callers, framework |
| **Res** | A **name** plus the configuration that picks which file backs it. | Applications and components |
| **Configuration** | The state that selects files: `locales` and `dark`. | Read by components, set by the application |

The rule that settles every API question: **a path is an Asset, a name is a Res.**

```rust
Image::from_path("res/images/dark/logo.png")  // Asset: this exact file, no resolution
res::image(ctx, "logo.png")                   // Res: whichever file the configuration picks
```

Only the name form is qualifier-aware. That is deliberate: if a path form could also resolve
qualifiers, "why did this image change?" would have two possible answers and neither would be
debuggable.

## 2. How other frameworks split this

| Framework | Name form | Path form | Who selects |
| --- | --- | --- | --- |
| Android | `R.drawable.logo` | — | `res/drawable-<qualifier>/` + runtime configuration |
| Compose Multiplatform | `Res.drawable.logo` (generated) | — | `composeResources/drawable-<qualifier>/` |
| Flutter | `AssetImage("assets/logo.png")` | `rootBundle.load(key)` | `2.0x/`, `3.0x/` by pixel ratio |
| Qt | — | `:/images/logo.png` | none (a `.qrc` has aliases only) |
| Slint | `@image-url("logo.png")` | — | bundled at build time, no runtime qualifiers |
| **winia** | `res::*` | `assets::*`, `Image::from_path` | the **Configuration**, always |

Two patterns repeat: frameworks that support qualifiers split name from path (Android, Compose MP,
Flutter), and frameworks that do not (Qt, Slint) have only paths. winia wants qualifiers, so it has to
have the split.

## 3. One layout, one qualifier chain

```text
res/strings/<qualifier>/strings.ftl
res/images/<qualifier>/<name>
res/fonts/<qualifier>/<name>
res/files/<qualifier>/<name>

res/images/logo.png                    no qualifier
res/images/dark/logo.png               dark
res/images/zh-Hant-TW/logo.png         one locale
res/images/zh-Hant-TW-dark/logo.png    a locale and dark
```

The type is a directory, not a prefix on the qualifier, and the qualifier is the whole directory
name — not several nested ones. Two rules follow from that shape: a human can see every variant of a
name with one `ls`, and one qualifier string can combine any dimensions without the tree getting
deeper as they are added.

`<qualifier>` is the same chain everywhere, most specific first, and it is generated from **one** function:

```text
zh-Hant-TW-dark → zh-Hant-TW → zh-Hant-dark → zh-Hant → zh-dark → zh → dark → (no qualifier)
```

Locale outranks dark: a Chinese device in dark mode prefers `res/strings/zh/` over `res/strings/dark/`,
and `res/strings/zh-dark/` over both. The reason is not that Android does it this way — nothing in
winia is parsed by AAPT — but that language is identity and palette is appearance, so a user who reads
Chinese should get Chinese text before they get dark colours. Whatever the resource type, the order is
identical: a second ordering would be a second source of truth.

## 3a. Why not Android's directory names

Android spells these `values-night/`, `drawable-xxhdpi/`, `font-*/`; winia deliberately does not, and the
reason is that nothing mechanical is being copied. A resource in winia lives in the **asset bundle**
(a directory next to the executable, or the APK's `assets/`), which AAPT never parses: the `-night` in a
file name would be a string we interpret ourselves, not a rule the platform enforces. Borrowing the
spelling would buy familiarity for Android developers and cost a second vocabulary inside winia, where
the theme layer already says `set_system_dark_mode`.

So the naming follows winia's own vocabulary:

| Question | Answer | Because |
| --- | --- | --- |
| `dark` or `night`? | `dark` | It names the colour scheme, not the time of day — a user can pick dark at noon and light at midnight, and the theme API already says dark |
| Type as prefix or as a directory? | directory | `res/images/dark/logo.png` reads without knowing Android, and one `ls` lists every variant of a name |
| One qualifier directory or several nested? | one | `zh-Hant-TW-dark` cannot grow deeper as dimensions are added |

The one thing kept from Android is the *ordering* rule — locale before appearance — and §3 explains why
that ordering stands on its own merits.

## 4. Density is not a qualifier

`Configuration` carries `locales` and `dark` only. Density is a **variant of one logical resource**, not
another selection: `logo.png` is one resource whose bytes may exist at 1x/2x/3x, and the manifest's
`density` field chooses among them after the qualifier directory is decided.

Android and Flutter agree on this split — `drawable-xxhdpi/` is a qualifier, `2.0x/` is a scale factor,
and neither system expresses the product as one dimension. Folding density into `Configuration` would
turn selection into a Cartesian product and make the chain unreadable.

### How a density variant is named

The packaging step (`winia-cli`) recognises a density marker in two places and strips it from the
logical id:

```text
res/images/logo@2x.png     a file-name suffix
res/images/2x/logo.png     a directory
```

The marker is a number followed by `x`; anything else after `@` stays in the id, so `notes@home.txt`
keeps its name. Each variant becomes one manifest entry — same `id`, different `density`, different
`packaged` path — and two files with the same id and density are rejected at packaging time rather than
resolved arbitrarily at runtime.

### How a lookup picks one

`AssetManifest::resolve(logical, density)` is the only matcher, and it answers in four steps:

1. an explicit variant path (one carrying a density, or a path that is not its own id) wins outright;
2. an exact density match, within 0.01;
3. otherwise the **smallest density above** the request — over-sharp beats blurred;
4. with nothing above, the largest available.

Step 3 is the one that matters on a 1.5× display: it gets the 2× image, not the 1× one stretched.

### Where the two selections meet

Qualifier first, density second, always in that order:

```text
res/images/logo.png
res/images/logo@2x.png
res/images/dark/logo.png          ← directory decides which image
res/images/dark/logo@2x.png       ← manifest entry decides which resolution
```

A file under `res/images/dark/` is *the same logical name* as one under `res/images/`; only the
qualified directory is chosen by the configuration, and only the manifest entry is chosen by density.

### Density and the caches

Every cache that keys on a path must key on the **density it resolved to** as well. The decode cache
already does (`DecodeKey::Asset(path, density × 100)`), which is what makes dragging a window from a 1×
to a 2× display re-decode instead of upscaling the first bitmap forever. A new cache that stores
resolution-dependent results without this is a bug waiting for a dual-monitor user.

## 5. Public API

```rust
pub mod res {
    pub struct Configuration { pub locales: Vec<LanguageIdentifier>, pub dark: bool }

    // Configuration
    pub fn configuration(ctx: &ComposeCtx) -> Arc<Configuration>;
    pub fn with_configuration<R>(state: Arc<State<Arc<Configuration>>>, f: impl FnOnce() -> R) -> R;
    pub fn set_locales(locales: Vec<LanguageIdentifier>);
    pub fn set_dark(dark: bool);
    pub fn parse_locale(tag: &str) -> Option<LanguageIdentifier>;

    // Text
    pub fn string(ctx: &ComposeCtx, key: &str) -> String;
    pub fn string_args(ctx: &ComposeCtx, key: &str, args: &[(&str, &str)]) -> String;
    pub fn plural(ctx: &ComposeCtx, key: &str, count: u64) -> String;
    pub fn install_messages(tag: &str, source: &str) -> bool;

    // Images, fonts and raw files
    pub fn image(name: &str) -> Image;
    pub fn register_font(family: &str, name: &str) -> Result<(), FontError>;
    pub fn bytes(name: &str) -> Option<Vec<u8>>;

    // Escape hatches, never qualifier-aware
    pub fn asset_path(name: &str) -> String;   // what a name resolves to right now, for debugging
    pub fn reload();
}
```

`winia::i18n` becomes a re-export of `res` for one release, so nothing breaks in a single step. The
`i18n.md` document keeps the message-format rules and points here for selection.

## 6. Resolution and indexing

Resolution is a lookup, not a scan: at bundle initialization the manifest is indexed once as
`(kind, name) -> [(qualifier, path, density)]`, and a lookup walks the qualifier chain against that
index. The current linear `AssetManifest::find` is fine for a handful of entries and quadratic in
practice for a real asset tree; the index removes the question.

A miss is cached as a miss. A locale with no file must not be re-read from disk every frame, and the
message store already does this (`Option<FluentBundle>`), so the index does the same.

## 7. Change semantics

| Event | What happens |
| --- | --- |
| `set_locales` / `set_dark` | `Configuration` state changes → readers recompose → `res::image` re-resolves, the font collection rebuilds (its cache keys on the revision), messages reload per qualifier |
| `reload()` | Parsed messages and resolved paths are dropped; the next lookup re-reads the bundle |
| Bundle generation change | Same as `reload`: caches key on `assets::generation()` as well |
| Process restart | An explicit `set_locales` / `set_dark` is restored before the first composition; a value the platform reported is not persisted, so the system stays authoritative until the application overrides it |

Nothing polls the filesystem. A debug build that wants live reload calls `res::reload()` from its own
watcher — the policy belongs to the application, not to the resource layer.

## 8. Missing resources

| Kind | Behaviour |
| --- | --- |
| Text | Renders the key itself, warns once per key in debug |
| Image | Debug builds draw a magenta box with a cross over the element's space and warn once per source; release keeps the space and draws nothing (`render/paint.rs::draw_missing_image_placeholder`, pinned by a raster pixel test) |
| Font | Logs once and falls back to the system font — a missing font must not take the UI down |

Silence would be worse than a wrong-looking screen: a blank image looks like a layout bug, and every
minute spent chasing it is a minute the warning would have saved.

## 9. Non-goals, with reasons

- **`R`-style compile-time ids.** Android generates them from resource directories during the build;
  Compose MP runs a Gradle plugin. winia has no build step that could generate them without adding a
  macro or a code generator, and the only thing it buys over a name is a compile-time typo check. Not
  worth a build dependency yet; revisit if an application ships hundreds of resources.
- **Android AAPT resources.** Already rejected in [`i18n.md`](i18n.md) §10: a second copy of every
  string, and `R` constants winia cannot have.
- **XML message files.** Compose MP uses `values/strings.xml`; FTL is already here, carries plural
  categories, and needs no XML parser.
- **Bundling at compile time** (Slint's model). winia's desktop story is a directory next to the
  executable and Android's is the APK's asset manager; a compile-time bundler would be a third one.

## 10. Migration

The library is pre-release, so names change directly rather than accumulating aliases:

| Today | Becomes |
| --- | --- |
| `i18n::string_resource` | `res::string` |
| `i18n::string_resource_args` | `res::string_args` |
| `i18n::plural_resource` | `res::plural` |
| `i18n::set_locales` / `set_night` / `configuration` | `res::set_locales` / `set_dark` / `configuration` |
| `i18n::install_messages` / `parse_locale` / `reload` | `res::*` |
| `Image::asset(name)` | `res::image(ctx, name)`; the raw path form becomes `Image::from_path` |
| `text::register_font(family, asset_path)` | `res::register_font(family, name)` |

`winia::i18n` stays as `pub use crate::res::*;` until the next release, so a caller can migrate one
import at a time.

## 11. Test strategy

| What | How |
| --- | --- |
| Qualifier chain | Table-driven: one configuration → the exact directory order, for text, image, and font alike |
| Index | A manifest with two densities of one name resolves to the density the caller asks for |
| Fallback | A name present only under `res/images/zh/` resolves when `zh-Hant-TW` is requested |
| Miss | Text returns the key; an image returns the placeholder; neither panics |
| Config change | `set_dark` switches which file an image resolves to, without rebuilding the composition |
| Compatibility | `winia::i18n::string` still resolves after the move |

## 12. Staged plan

**P0 — the module and the resolver.** `res::*` public surface, `Configuration`, the shared qualifier
function, the manifest index, `res::image` + `Image::from_path`, `res::register_font`; `i18n` becomes a
re-export. The date picker and the demo move to the new names.

**P1 — resources on disk.** `res/images/`, `res/fonts/` integration coverage through a temp asset root;
`res/files/` raw access; the missing-resource placeholder.

**P2 — configuration persistence.** Implemented (§13): an explicit `set_locales` / `set_dark` is
written to the application record and restored on the next run, while the platform's own value is never
persisted.

## 13. Persistence: only an explicit choice is restored

A restart has to answer one question: whose language wins, the one the user picked in this
application or the one the operating system reports? The answer here is **the application's, but only
when the application actually chose**.

| Call | Explicit? | Persisted? | Stops the platform value on the next run? |
| --- | --- | --- | --- |
| `res::set_locales` | yes | yes | yes |
| `res::set_dark` | yes | yes | yes |
| `res::adopt_platform_locales` (the Android bridge) | no | no | no |

The alternative — always restoring the last known value — makes the application deaf to a later
system-language change, because the stale copy always wins. Not persisting at all loses the user's
in-app choice on every launch. Restoring only an explicit choice is what Android's per-app language
does, and it is the only rule that satisfies both.

Storage is the application record in `runtime::saveable::persist::PersistStore` (`app.json` beside the
window snapshots), written atomically and refused when unreadable, oversized or of the wrong version.
With no store configured nothing is written and the behaviour degrades to in-process only, which is
what the tests use.

Verified end to end on the desktop demo: an explicit `de-DE` run writes
`{"configuration":{"locales":["de-DE"]}}`, a second run with no locale argument still renders German,
and a third run without the store renders the platform's `zh-CN` — so the German in run two came from
the record and not from the environment.

## 14. Open decisions

- Nothing open: P0, P1 and P2 are implemented. The next resource-layer question would be compile-time
  ids (§9), which stays a non-goal until a real application needs it.
