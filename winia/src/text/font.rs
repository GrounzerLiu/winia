//! Font infrastructure — a thread-local `FontCollection` cache.
//!
//! Loading a font manager is one of the most expensive things text rendering does. This module
//! keeps one `FontCollection` per thread so the render layer and the measure layer share it.
//! Asset fonts are registered lazily: the collection is rebuilt when the font epoch changes.

use skia_safe::textlayout::{FontCollection, TypefaceFontProvider};
// `FontStyle` is used by the tests below; the module itself only needs `FontMgr`.
#[allow(unused_imports)]
use skia_safe::{Data, FontMgr, FontStyle};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum FontError {
    #[error("font family name must not be empty")]
    EmptyFamily,
    #[error("font asset path must not be empty")]
    EmptyAsset,
    #[error("font data is not a valid typeface")]
    InvalidFont,
}

enum FontSource {
    Asset(String),
    /// A resource name resolved through the qualifier chain when the collection is built.
    ///
    /// Resolving there rather than at registration is what lets a locale or dark switch pick a
    /// different file: the collection is rebuilt when the configuration revision moves.
    Resource(String),
    Bytes(Vec<u8>),
}

struct AssetFont {
    family: String,
    source: FontSource,
}

static ASSET_FONTS: LazyLock<Mutex<Vec<AssetFont>>> = LazyLock::new(|| Mutex::new(Vec::new()));
static FONT_EPOCH: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static FONT_COLLECTION: RefCell<Option<(u64, u64, FontCollection)>> =
        const { RefCell::new(None) };
}

/// Register a font loaded from the application asset bundle.
///
/// The bytes are resolved lazily when the font collection is built, so this may be called before
/// the application event loop initializes the bundle.
pub fn register_font(family: &str, asset: &str) -> Result<(), FontError> {
    if family.trim().is_empty() {
        return Err(FontError::EmptyFamily);
    }
    if asset.trim().is_empty() {
        return Err(FontError::EmptyAsset);
    }
    let mut fonts = ASSET_FONTS
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    fonts.push(AssetFont {
        family: family.to_owned(),
        source: FontSource::Asset(asset.to_owned()),
    });
    FONT_EPOCH.fetch_add(1, Ordering::Release);
    Ok(())
}

/// Register a font by resource name; [`crate::res::register_font`] is the public entry point.
///
/// The name is resolved when the collection is built, so a locale or dark change selects a different
/// file. A name that resolves to nothing falls through to the name as given, which keeps a caller
/// passing a real asset path working.
pub fn register_font_resource(family: &str, name: &str) -> Result<(), FontError> {
    if family.trim().is_empty() {
        return Err(FontError::EmptyFamily);
    }
    if name.trim().is_empty() {
        return Err(FontError::EmptyAsset);
    }
    let mut fonts = ASSET_FONTS
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    fonts.push(AssetFont {
        family: family.to_owned(),
        source: FontSource::Resource(name.to_owned()),
    });
    FONT_EPOCH.fetch_add(1, Ordering::Release);
    Ok(())
}

/// Register a font from bytes, validating that Skia can parse it.
pub fn register_font_bytes(family: &str, bytes: Vec<u8>) -> Result<(), FontError> {
    if family.trim().is_empty() {
        return Err(FontError::EmptyFamily);
    }
    if FontMgr::default()
        .new_from_data(Data::new_copy(&bytes), None)
        .is_none()
    {
        return Err(FontError::InvalidFont);
    }
    let mut fonts = ASSET_FONTS
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    fonts.push(AssetFont {
        family: family.to_owned(),
        source: FontSource::Bytes(bytes),
    });
    FONT_EPOCH.fetch_add(1, Ordering::Release);
    Ok(())
}

/// Drop every registered asset font and refresh the epoch.
///
/// Test-only: `ASSET_FONTS` is process-global, so a test that registers a fixture leaves it
/// visible to every test that runs afterwards in the same process. A suite that measures text and
/// another that registers fonts then disagree about the fallback chain, which is a property of the
/// test order rather than of the code. Callers pair it with `test_lock::lock`.
#[cfg(test)]
pub(crate) fn clear_registered_fonts() {
    ASSET_FONTS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clear();
    FONT_EPOCH.fetch_add(1, Ordering::Release);
}

/// A CLONE of the collection: Skia wants its own handle at every use site.
pub fn get_font_collection() -> FontCollection {
    let epoch = FONT_EPOCH.load(Ordering::Acquire);
    // The asset generation covers a reloaded bundle; the configuration revision covers a locale or
    // dark change, which can select a different file for a resource font.
    let asset_epoch = crate::assets::generation()
        .wrapping_mul(1_000_003)
        .wrapping_add(crate::res::revision());
    FONT_COLLECTION.with(|cache| {
        if let Some((cached_epoch, cached_assets, collection)) = cache.borrow().as_ref()
            && *cached_epoch == epoch
            && *cached_assets == asset_epoch
        {
            return collection.clone();
        }

        let mut collection = FontCollection::new();
        let system = FontMgr::default();
        collection.set_default_font_manager(system.clone(), None);

        let fonts = ASSET_FONTS
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if !fonts.is_empty() {
            let mut provider = TypefaceFontProvider::new();
            for font in fonts.iter() {
                let bytes = match &font.source {
                    FontSource::Bytes(bytes) => Some(bytes.clone()),
                    FontSource::Asset(path) => match crate::assets::load(path) {
                        Some(bytes) => Some(bytes),
                        None => {
                            log::warn!("[fonts] asset not found: {path}");
                            None
                        }
                    },
                    FontSource::Resource(name) => {
                        let path = crate::res::resource_path(crate::res::ResourceKind::Fonts, name);
                        match crate::assets::load(&path) {
                            Some(bytes) => Some(bytes),
                            None => {
                                log::warn!(
                                    "[fonts] resource not found: {name} (resolved to {path})"
                                );
                                None
                            }
                        }
                    }
                };
                let Some(bytes) = bytes else {
                    continue;
                };
                let Some(typeface) = system.new_from_data(Data::new_copy(&bytes), None) else {
                    log::warn!("[fonts] invalid typeface for family {}", font.family);
                    continue;
                };
                provider.register_typeface(typeface, font.family.as_str());
            }
            collection.set_asset_font_manager(Some(FontMgr::from(provider)));
        }
        drop(fonts);

        *cache.borrow_mut() = Some((epoch, asset_epoch, collection.clone()));
        collection
    })
}

#[cfg(test)]
pub(crate) mod test_lock {
    //! Tests that register asset fonts or measure text against them share the process-global
    //! `ASSET_FONTS` list and its epoch-keyed collection cache. Run them one at a time: a
    //! registration landing between another test's measure and its assertion changes the font
    //! fallback it resolves, which showed up as an intermittent baseline shift in
    //! `paragraph::tests::a_line_height_centres_the_leading`.

    pub(crate) static FONT_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Bind for the whole test; dropping it releases the lock.
    pub(crate) fn lock() -> std::sync::MutexGuard<'static, ()> {
        FONT_SERIAL
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_font_bytes() {
        let _serial = test_lock::lock();
        assert!(matches!(
            register_font_bytes("WiniaBroken", vec![0, 1, 2, 3]),
            Err(FontError::InvalidFont)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn registers_a_system_font_fixture() {
        let _serial = test_lock::lock();
        let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\consola.ttf") else {
            return;
        };
        register_font_bytes("WiniaTestMono", bytes).unwrap();
        let mut collection = get_font_collection();
        let faces = collection.find_typefaces(&["WiniaTestMono"], FontStyle::normal());
        assert!(!faces.is_empty(), "registered typeface is resolvable");
        let system_faces = collection.find_typefaces(&["Consolas"], FontStyle::normal());
        assert!(
            !system_faces.is_empty(),
            "system fonts remain available as fallback"
        );
        // Leave the process as this test found it: `ASSET_FONTS` outlives the test, and a fixture
        // left behind changes the fallback chain every later measurement resolves.
        clear_registered_fonts();
    }
}
