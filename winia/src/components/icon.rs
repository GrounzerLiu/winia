//! The Icon component and vector-icon infrastructure.
//!
//! Differences from Compose `Icon` (intentional):
//! - No icons are bundled by default (variable-font glyphs require the `material-symbols-*` features);
//! - Four sources are supported: SVG path strings, full SVG document strings, image file paths,
//!   and variable-font symbols (when the feature is enabled);
//! - `auto_mirror` is an explicit property (off by default); when enabled, the icon mirrors along the layout direction (RTL);
//! - Variable-font axes FILL / GRAD / opsz / wght support animation (evaluated at render time; repaints without recomposing).
//!
//! All SVG rendering goes through Skia's built-in `svg::Dom` (no in-house path parsing):
//! Bare path data is wrapped into a minimal `<svg viewBox="0 0 24 24">` document before being handed to Dom.

use crate::composable;
use crate::graphics::Color;
use crate::graphics::{IconSource, IconSpec, SymbolAxes};
use crate::modifier::Modifier;
use crate::runtime::composer::ComposeCtx;
use crate::theme::WiniaTheme;
use std::sync::Arc;

// Tint (three states: Auto tints single-colour sources with the theme colour / multi-colour sources stay untinted; explicitly overridable)
// ─────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub enum Tint {
    /// Tints the single-colour sources — `SvgPath`, `Svg` and `Symbol` — with the current content colour;
    /// `File` keeps its own colours.
    ///
    /// The tint is applied as an `SrcIn` blend while the icon is drawn (`render::draw_icon`), so an SVG *document* carrying several
    /// fills is flattened to one colour and nothing reports it. Compose behaves the same way and warns about
    /// it in `Icon`'s KDoc; use `Tint::None` when the artwork is meant to be multi-coloured.
    Auto,
    /// An explicit tint — a literal, a state or a closure. A dynamic one is read at paint time, so a glyph
    /// follows the colour without the icon recomposing.
    Color(crate::graphics::Dyn<Color>),
    None,
}

impl From<Color> for Tint {
    fn from(c: Color) -> Self {
        Tint::Color(crate::graphics::Dyn::Static(c))
    }
}

impl From<Option<Color>> for Tint {
    fn from(o: Option<Color>) -> Self {
        match o {
            Some(c) => Tint::Color(crate::graphics::Dyn::Static(c)),
            None => Tint::None,
        }
    }
}

impl From<crate::graphics::Dyn<Color>> for Tint {
    fn from(c: crate::graphics::Dyn<Color>) -> Self {
        Tint::Color(c)
    }
}

impl From<crate::runtime::state::State<Color>> for Tint {
    fn from(s: crate::runtime::state::State<Color>) -> Self {
        Tint::Color(crate::graphics::Dyn::from(&s))
    }
}

impl From<&crate::runtime::state::State<Color>> for Tint {
    fn from(s: &crate::runtime::state::State<Color>) -> Self {
        Tint::Color(crate::graphics::Dyn::from(s))
    }
}

impl PartialEq for Tint {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Tint::Auto, Tint::Auto) | (Tint::None, Tint::None) => true,
            (Tint::Color(a), Tint::Color(b)) => a.same_parameter(b),
            _ => false,
        }
    }
}

impl Tint {
    /// `Auto` tints the single-colour sources with the current content colour and leaves `File` alone.
    /// `None` means "leave the source as it is" — except for a glyph, which has no colour of its own
    /// (`IconSource::carries_no_colour`), where that would paint it BLACK and vanish on a dark surface.
    fn resolve(
        self,
        source: &IconSource,
        default_content: Color,
    ) -> Option<crate::graphics::Dyn<Color>> {
        use crate::graphics::Dyn;
        match self {
            Tint::Auto => source
                .default_tinted()
                .then_some(Dyn::Static(default_content)),
            Tint::Color(c) => Some(c),
            Tint::None => source
                .carries_no_colour()
                .then_some(Dyn::Static(default_content)),
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────
/// The Icon component — multiple sources, tint, autoMirror, and variable axes (when the feature is enabled).
///
/// ```ignore
/// Icon::svg_path("M19 13h-6v6h-2v-6H5v-2h6V5h2v6h6v2z")
///     .tint(theme.primary)
///     .build(ctx);
/// ```
pub struct Icon {
    source: IconSource,
    tint: Tint,
    auto_mirror: bool,
    size: Option<crate::layout::SizeValue>,
    content_description: Option<String>,
    axes: SymbolAxes,
    modifier: Modifier,
}

impl Icon {
    pub fn new(source: impl Into<IconSource>) -> Self {
        Self {
            source: source.into(),
            tint: Tint::Auto,
            auto_mirror: false,
            size: None,
            content_description: None,
            axes: SymbolAxes::default(),
            modifier: Modifier::new(),
        }
    }

    pub fn svg_path(data: impl Into<Arc<str>>) -> Self {
        Self::new(IconSource::svg_path(data))
    }

    pub fn svg(data: impl Into<Arc<str>>) -> Self {
        Self::new(IconSource::svg(data))
    }

    pub fn file(path: impl Into<Arc<str>>) -> Self {
        Self::new(IconSource::file(path))
    }

    #[cfg(any(
        feature = "material-symbols-outlined",
        feature = "material-symbols-rounded",
        feature = "material-symbols-sharp"
    ))]
    pub fn symbol(symbol: crate::icon::MaterialSymbol) -> Self {
        Self::new(IconSource::symbol(symbol))
    }

    pub fn tint(mut self, tint: impl Into<Tint>) -> Self {
        self.tint = tint.into();
        self
    }

/// When enabled, the icon follows the layout direction (mirrors horizontally under RTL). Defaults to false.
    pub fn auto_mirror(mut self, enabled: bool) -> Self {
        self.auto_mirror = enabled;
        self
    }

    /// Override the size. Takes whatever `Modifier::size` takes — `f32`, `Dimension`, or a `SizeValue`
    /// including a `Dynamic` closure — so an icon can follow a size animated at LAYOUT time without
    /// recomposing. Unset, the source's own measurement is used (24×24 when it has none).
    pub fn size(mut self, size: impl Into<crate::layout::SizeValue>) -> Self {
        self.size = Some(size.into());
        self
    }

    /// The node's accessible name. `build` publishes it as an `Image` semantics node, so a described icon
    /// is announced by that name; an icon WITHOUT one publishes nothing at all, which is Compose's
    /// decorative case (`material3/Icon.kt:146-154`) — not the same as being announced as empty.
    /// (This doc used to say the description was merely stored until the semantics tree existed.)
    pub fn content_description(mut self, desc: impl Into<String>) -> Self {
        self.content_description = Some(desc.into());
        self
    }

    /// The description this icon was given, or `None` when it is decorative — the same value `build`
    /// turns into an `Image` semantics node. Nothing in this crate reads it: `build` takes the field
    /// directly, as the other builders here do, so this is the query for a caller that holds an `Icon`
    /// and wants to know what it would announce before composing it.
    pub fn content_description_value(&self) -> Option<&str> {
        self.content_description.as_deref()
    }

    #[cfg(any(
        feature = "material-symbols-outlined",
        feature = "material-symbols-rounded",
        feature = "material-symbols-sharp"
    ))]
    pub fn fill(mut self, v: impl Into<AxisValue>) -> Self {
        self.axes.fill = v.into();
        self
    }

    #[cfg(any(
        feature = "material-symbols-outlined",
        feature = "material-symbols-rounded",
        feature = "material-symbols-sharp"
    ))]
    pub fn grad(mut self, v: impl Into<AxisValue>) -> Self {
        self.axes.grad = v.into();
        self
    }

    #[cfg(any(
        feature = "material-symbols-outlined",
        feature = "material-symbols-rounded",
        feature = "material-symbols-sharp"
    ))]
    pub fn opsz(mut self, v: impl Into<AxisValue>) -> Self {
        self.axes.opsz = v.into();
        self
    }

    #[cfg(any(
        feature = "material-symbols-outlined",
        feature = "material-symbols-rounded",
        feature = "material-symbols-sharp"
    ))]
    pub fn wght(mut self, v: impl Into<AxisValue>) -> Self {
        self.axes.wght = v.into();
        self
    }

    pub fn modifier(mut self, modifier: Modifier) -> Self {
        self.modifier = self.modifier.then(modifier);
        self
    }

    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx) {
        ctx.changed(&self.source);
        ctx.changed(&self.tint);
        ctx.changed(&self.auto_mirror);
        ctx.changed(&self.axes);
        // The `Symbol` + `None` rule lives in `Tint::resolve`, with the rest of the tint policy.
        let tint = self.tint.resolve(&self.source, WiniaTheme::content_color());
        // An explicit size applies to both axes; otherwise the source's own measurement wins, which for an
        // SVG document need not be square.
        let (width, height) = match self.size.clone() {
            Some(size) => (size.clone(), size),
            None => {
                let (w, h) = self.source.intrinsic_size().unwrap_or((24.0, 24.0));
                (
                    crate::layout::SizeValue::from(w),
                    crate::layout::SizeValue::from(h),
                )
            }
        };
        let spec = IconSpec {
            source: self.source,
            tint,
            auto_mirror: self.auto_mirror,
            axes: self.axes,
        };
        // An icon that was given a description is an image with a name; one without is decorative
        // and must stay out of the semantics tree entirely (Compose: a null `contentDescription` is
        // "not announced", which is not the same as "announced as empty").
        // `size` stays AHEAD of the caller's modifier and only the semantics go after it. Appending the whole
        // chain after the caller made their own `.size(..)` win here and lose for every other component,
        // because only the LAST size element per axis survives — a silent change to public behaviour. The
        // thing that needed fixing was the semantics precedence, so only that moved.
        let mut modifier = Modifier::new().size(width, height).then(self.modifier);
        if let Some(description) = self.content_description.as_deref() {
            modifier = modifier.semantics(
                crate::semantics::SemanticsConfig::new()
                    .role(crate::semantics::SemanticsRole::Image)
                    .content_description(description),
            );
        }
        let modifier = modifier.draw_icon(spec);
        let key = ctx.next_key();
        // `start_leaf` / `end_node`, as `image.rs` does. A restartable group around an EMPTY body only adds
        // group bookkeeping — the body has already run — and reads like a body that was skipped. The
        // alignment is dead config too: a childless node is centred by `fit_rect`, not by its layout.
        ctx.start_leaf(key, modifier);
        ctx.end_node();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeColors;

    #[test]
    fn tint_auto_resolves_by_source() {
        let theme = ThemeColors::light_from_seed(0x6750A4);
        let path_src = IconSource::svg_path("M0 0h1z");
        assert_eq!(
            Tint::Auto
                .resolve(&path_src, theme.on_surface)
                .map(|t| t.eval()),
            Some(theme.on_surface)
        );
        let file_src = IconSource::file("logo.png");
        assert_eq!(
            Tint::Auto
                .resolve(&file_src, theme.on_surface)
                .map(|t| t.eval()),
            None,
            "a file keeps its own colours"
        );
        assert_eq!(
            Tint::None
                .resolve(&path_src, theme.on_surface)
                .map(|t| t.eval()),
            None
        );
        assert_eq!(
            Tint::Color(Color::RED.into())
                .resolve(&file_src, theme.on_surface)
                .map(|t| t.eval()),
            Some(Color::RED)
        );
    }

    /// A state-driven tint is a PARAMETER read at paint: one painted spec follows the state, and two
    /// specs backed by states compare equal (changing the state is not a new request).
    #[test]
    fn a_state_driven_tint_is_read_at_paint() {
        use crate::runtime::composer::Composer;
        use crate::runtime::state::State;

        let theme = ThemeColors::light_from_seed(0x6750A4);
        let tint = State::new(Color::RED);
        let mut composer = Composer::new();
        composer.compose(|ctx| {
            WiniaTheme::with_theme(theme.clone(), ctx, |ctx| {
                Icon::svg_path("M0 0h1v1z").tint(&tint).build(ctx);
            });
        });
        composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));

        let painted = |composer: &Composer| -> crate::graphics::Dyn<Color> {
            composer
                .arena_nodes()
                .iter()
                .find_map(|node| {
                    node.modifier.elements().iter().find_map(|el| match el {
                        crate::modifier::ModifierElement::DrawIcon { spec } => spec.tint.clone(),
                        _ => None,
                    })
                })
                .expect("the icon paints a tint")
        };

        let spec = painted(&composer);
        assert!(
            spec.is_dynamic(),
            "an Icon::tint(&state) is a paint-time carrier"
        );
        assert_eq!(spec.eval(), Color::RED);
        tint.set(Color::BLUE);
        assert_eq!(
            spec.eval(),
            Color::BLUE,
            "the SAME element reads the new value"
        );
        assert_eq!(painted(&composer).eval(), Color::BLUE);

        // Two specs backed by the same kind of request are the same parameter; a literal is not.
        let build = |tint: Option<crate::graphics::Dyn<Color>>| IconSpec {
            source: IconSource::svg_path("M0 0h1z"),
            tint,
            auto_mirror: false,
            axes: SymbolAxes::default(),
        };
        let same_kind = build(Some(crate::graphics::Dyn::from(&State::new(Color::GREEN))));
        assert_eq!(build(Some(crate::graphics::Dyn::from(&tint))), same_kind);
        assert_ne!(build(Some(Color::RED.into())), same_kind);
    }

    /// A changed tint must reach the painted spec, and repainting unchanged must keep it. NOT a test of Skip:
    /// `Icon` is a leaf (`start_leaf`/`end_node`), so there is no restartable group inside it to skip and the
    /// node always receives the current frame's modifier — an earlier name claimed otherwise.
    #[test]
    fn a_changed_tint_reaches_the_painted_icon() {
        use crate::runtime::composer::Composer;
        use crate::runtime::state::State;

        let theme = ThemeColors::light_from_seed(0x6750A4);
        let tint = State::new(Color::RED);
        let mut composer = Composer::new();
        let mut compose = |composer: &mut Composer| {
            let chosen = tint.get();
            composer.compose(|ctx| {
                WiniaTheme::with_theme(theme.clone(), ctx, |ctx| {
                    Icon::svg_path("M0 0h1v1z").tint(chosen).build(ctx);
                });
            });
            composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
        };
        let painted_tint = |composer: &Composer| -> Option<Color> {
            composer.arena_nodes().iter().find_map(|node| {
                node.modifier.elements().iter().find_map(|el| match el {
                    crate::modifier::ModifierElement::DrawIcon { spec } => {
                        spec.tint.as_ref().map(|t| t.eval())
                    }
                    _ => None,
                })
            })
        };

        compose(&mut composer);
        assert_eq!(
            painted_tint(&composer),
            Some(Color::RED),
            "the first frame paints the tint"
        );

        // Painting again with nothing changed must keep the same spec.
        compose(&mut composer);
        assert_eq!(
            painted_tint(&composer),
            Some(Color::RED),
            "an unchanged frame paints the same tint"
        );

        tint.update(|c| *c = Color::BLUE);
        compose(&mut composer);
        assert_eq!(
            painted_tint(&composer),
            Some(Color::BLUE),
            "a changed tint re-enters the leaf"
        );
    }
}
