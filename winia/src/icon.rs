//! Material Symbols variable-font icons (compiled only when the corresponding cargo feature is enabled).
//!
//! Nothing is enabled by default — `Icon` ships with no built-in icons. Once enabled:
//! - Embeds the Material Symbols variable font for the corresponding theme (Outlined / Rounded / Sharp);
//! - Provides 4200+ codepoint constants (e.g. `Outlined::ADD`, `Rounded::ARROW_BACK`);
//! - Supports the variable axes FILL / GRAD / opsz / wght (see `docs/icon.md` for ranges).
//!
//! Font and codepoint table source: <https://github.com/google/material-design-icons>
//! (Apache License 2.0, see the NOTICE in this directory).

/// The Skia and std types the symbol path needs. `Typeface`, `Font`, `TextBlob`, `FontMgr`,
/// `FontArguments` and the variation coordinates are all used by name below, so the imports have to be
/// gated on the same features the code is — without them the module does not compile at all.
#[cfg(any(
    feature = "material-symbols-outlined",
    feature = "material-symbols-rounded",
    feature = "material-symbols-sharp"
))]
use skia_safe::font_arguments::{VariationPosition, variation_position::Coordinate};
#[cfg(any(
    feature = "material-symbols-outlined",
    feature = "material-symbols-rounded",
    feature = "material-symbols-sharp"
))]
use skia_safe::{Font, FontArguments, FontMgr, FourByteTag, TextBlob, Typeface};
#[cfg(any(
    feature = "material-symbols-outlined",
    feature = "material-symbols-rounded",
    feature = "material-symbols-sharp"
))]
use std::sync::OnceLock;

#[cfg(feature = "material-symbols-outlined")]
mod outlined;
#[cfg(feature = "material-symbols-outlined")]
pub use outlined::*;

#[cfg(feature = "material-symbols-rounded")]
mod rounded;
#[cfg(feature = "material-symbols-rounded")]
pub use rounded::*;

#[cfg(feature = "material-symbols-sharp")]
mod sharp;
#[cfg(feature = "material-symbols-sharp")]
pub use sharp::*;

#[cfg(any(
    feature = "material-symbols-outlined",
    feature = "material-symbols-rounded",
    feature = "material-symbols-sharp"
))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MaterialSymbol {
    #[cfg(feature = "material-symbols-outlined")]
    Outlined(&'static str),
    #[cfg(feature = "material-symbols-rounded")]
    Rounded(&'static str),
    #[cfg(feature = "material-symbols-sharp")]
    Sharp(&'static str),
}

#[cfg(any(
    feature = "material-symbols-outlined",
    feature = "material-symbols-rounded",
    feature = "material-symbols-sharp"
))]
impl MaterialSymbol {
    pub(crate) fn codepoint(self) -> &'static str {
        match self {
            #[cfg(feature = "material-symbols-outlined")]
            MaterialSymbol::Outlined(cp) => cp,
            #[cfg(feature = "material-symbols-rounded")]
            MaterialSymbol::Rounded(cp) => cp,
            #[cfg(feature = "material-symbols-sharp")]
            MaterialSymbol::Sharp(cp) => cp,
        }
    }
}

#[cfg(feature = "material-symbols-outlined")]
static FONT_OUTLINED: &[u8] = winia_material_symbols_outlined::FONT;
#[cfg(feature = "material-symbols-rounded")]
static FONT_ROUNDED: &[u8] = winia_material_symbols_rounded::FONT;
#[cfg(feature = "material-symbols-sharp")]
static FONT_SHARP: &[u8] = winia_material_symbols_sharp::FONT;

#[cfg(feature = "material-symbols-outlined")]
fn typeface_outlined() -> &'static Typeface {
    static T: OnceLock<Typeface> = OnceLock::new();
    T.get_or_init(|| {
        FontMgr::default()
            .new_from_data(FONT_OUTLINED, None)
            .expect("Material Symbols Outlined 字体加载失败")
    })
}

#[cfg(feature = "material-symbols-rounded")]
fn typeface_rounded() -> &'static Typeface {
    static T: OnceLock<Typeface> = OnceLock::new();
    T.get_or_init(|| {
        FontMgr::default()
            .new_from_data(FONT_ROUNDED, None)
            .expect("Material Symbols Rounded 字体加载失败")
    })
}

#[cfg(feature = "material-symbols-sharp")]
fn typeface_sharp() -> &'static Typeface {
    static T: OnceLock<Typeface> = OnceLock::new();
    T.get_or_init(|| {
        FontMgr::default()
            .new_from_data(FONT_SHARP, None)
            .expect("Material Symbols Sharp 字体加载失败")
    })
}

#[cfg(any(
    feature = "material-symbols-outlined",
    feature = "material-symbols-rounded",
    feature = "material-symbols-sharp"
))]
fn typeface_for(symbol: MaterialSymbol) -> &'static Typeface {
    match symbol {
        #[cfg(feature = "material-symbols-outlined")]
        MaterialSymbol::Outlined(_) => typeface_outlined(),
        #[cfg(feature = "material-symbols-rounded")]
        MaterialSymbol::Rounded(_) => typeface_rounded(),
        #[cfg(feature = "material-symbols-sharp")]
        MaterialSymbol::Sharp(_) => typeface_sharp(),
    }
}

/// Builds a glyph `TextBlob` from the variable-axis parameters.
///
/// Axis ranges (official): FILL 0..=1, GRAD -50..=200, opsz 20..=48, wght 100..=700.
/// The caller is responsible for clamping first; this function only passes the values through.
#[cfg(any(
    feature = "material-symbols-outlined",
    feature = "material-symbols-rounded",
    feature = "material-symbols-sharp"
))]
pub(crate) fn symbol_text_blob(
    symbol: MaterialSymbol,
    size: f32,
    fill: f32,
    grad: f32,
    opsz: f32,
    wght: f32,
) -> Option<TextBlob> {
    // The drawing path must not panic: returns `None` when the axis parameters or glyph lookup fail, and the render layer skips drawing
    let typeface = typeface_for(symbol).clone_with_arguments(
        &FontArguments::new().set_variation_design_position(VariationPosition {
            coordinates: &[
                Coordinate {
                    axis: FourByteTag::from_chars('F', 'I', 'L', 'L'),
                    value: fill,
                },
                Coordinate {
                    axis: FourByteTag::from_chars('G', 'R', 'A', 'D'),
                    value: grad,
                },
                Coordinate {
                    axis: FourByteTag::from_chars('o', 'p', 's', 'z'),
                    value: opsz,
                },
                Coordinate {
                    axis: FourByteTag::from_chars('w', 'g', 'h', 't'),
                    value: wght,
                },
            ],
        }),
    )?;
    let font = Font::new(&typeface, size);
    TextBlob::new(symbol.codepoint(), &font)
}
