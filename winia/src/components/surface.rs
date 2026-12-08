//! Surface component — aligned with Compose material3 `Surface`
//!
//! Responsibilities modeled on Compose `Surface` (from the source comments):
//! 1. **Clipping** — clips children to `shape`
//! 2. **Borders** — draws a border if `shape` has one
//! 3. **Background** — fills `color` under `shape` (for the `surface` color with a tonal overlay:
//!    only when the base color is exactly `theme.surface` and `tonal_elevation > 0` and the tonal switch is on,
//!    the `surface_tint` is layered on per Compose `ColorScheme.applyTonalElevation`)
//! 4. **Content color** — `content_color` is the default color for child content (Text/Icon); when unset,
//!    it matches by theme (`color == theme.surface` → `on_surface`, otherwise the upper-level value is kept)
//! 5. Blocking touch propagation behind the surface
//!
//! Difference from Card: `Surface` is a **general container primitive** (without M3 Card's stateful color resolution),
//! responsible only for the "visual base plate" — shadow → border → background → clip, plus three optional interaction overloads:
//! `on_click`（clickable）、`selectable(selected, on_click)`、`toggleable(checked, on_checked_change)`。
//! The panel (BottomSheet) uses `Surface` to host anchoredDraggable + nestedScroll (aligned
//! Compose：`Surface { .nestedScroll(...).anchoredDraggable(...) }`）。

use crate::composable;
use crate::graphics::{Color, Shape};
use crate::input::interaction::MutableInteractionSource;
use crate::modifier::Modifier;
use crate::runtime::composer::{ComposeCtx, GroupStatus};
use crate::selection::ToggleableState;
use std::sync::Arc;

/// `ColorScheme.surfaceColorAtElevation` (Compose `ColorScheme.kt:1125-1129`) — layers, by elevation,
/// `surfaceTint` over `surface`. The formula matches Compose verbatim: `alpha = ((4.5·ln(elev+1)) + 2) / 100`,
/// then `surfaceTint(alpha).compositeOver(surface)`; winia uses `Color::overlay` for the same alpha compositing.
/// With elevation 0, returns `surface` as-is.
fn surface_color_at_elevation(theme: crate::theme::ThemeColors, elevation: f32) -> Color {
    if elevation <= 0.0 {
        return theme.surface;
    }
    let alpha = ((4.5 * (elevation + 1.0).ln()) + 2.0) / 100.0;
    theme.surface.overlay(theme.surface_tint, alpha)
}

/// The colour a `Surface` paints for `color`: Compose's tonal overlay, applied when — and only
/// when — the background IS `surface` (`ColorScheme.kt:1540-1543`) and the tonal switch is on,
/// using the ABSOLUTE elevation (this surface's own plus everything above it, `Surface.kt:106`).
///
/// `pub(crate)` because a component that paints a surface-coloured container without a
/// `Surface` must resolve the same colour: the FAB is one — its Compose form is a `Surface`
/// (`FloatingActionButton.kt:155`).
pub(crate) fn tonal_background(
    theme: crate::theme::ThemeColors,
    color: Color,
    tonal_elevation: f32,
) -> Color {
    if color == theme.surface && crate::theme::WiniaTheme::tonal_elevation_enabled() {
        surface_color_at_elevation(
            theme,
            crate::theme::WiniaTheme::absolute_tonal_elevation() + tonal_elevation,
        )
    } else {
        color
    }
}

/// Border stroke (aligns with Compose `BorderStroke(width, color)` — winia expresses it as (f32, Color);
/// shape is passed at draw time). To match the Compose Surface parameter name, this uses `border: Option<Border>`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceBorder {
    pub width: f32,
    pub color: Color,
}

impl SurfaceBorder {
    pub fn new(width: f32, color: Color) -> Self {
        Self { width, color }
    }
}

/// Interaction mode (aligns with Compose `Surface`'s three interaction overloads, but winia has no selectable/toggleable
/// modifier primitives — they are expressed uniformly with clickable_with_source + ripple, with semantic differences dispatched via callbacks).
#[derive(Clone)]
enum SurfaceInteraction {
    /// Display only (no interaction, no ripple) — models Compose `Surface()`
    None,
    /// Clickable — models Compose `Surface(onClick=...)`
    Click(Arc<dyn Fn() + Send + Sync>),
    /// Selectable (`selected` + onClick) — models Compose `Surface(selected, onClick=...)`
    Select {
        selected: bool,
        on_click: Arc<dyn Fn() + Send + Sync>,
    },
    /// Toggleable (`checked` + onCheckedChange) — models Compose `Surface(checked, onCheckedChange=...)`
    Toggle {
        checked: ToggleableState,
        on_checked_change: Arc<dyn Fn(ToggleableState) + Send + Sync>,
    },
}

/// General visual base plate (models Compose material3 `Surface`).
pub struct Surface {
    shape: Shape,
    color: Option<Color>,
    content_color: Option<Color>,
    tonal_elevation: f32,
    shadow_elevation: f32,
    border: Option<SurfaceBorder>,
    modifier: Modifier,
    /// Interaction mode (None = display only; Click/Select/Toggle = the three interaction overloads)
    interaction: SurfaceInteraction,
    /// Whether enabled (aligns with Compose `enabled` — no interaction response when disabled; Surface itself has no
    /// disabled container color variant; visuals are handled by the caller)
    enabled: bool,
    /// Interaction source (None = remembered internally at build time — models Compose's optional injection)
    interaction_source: Option<MutableInteractionSource>,
}

impl Surface {
    /// Creates a Surface with defaults `shape=Rectangle`, `color=theme.surface`.
    pub fn new() -> Self {
        Self {
            shape: Shape::Rectangle,
            color: None,
            content_color: None,
            tonal_elevation: 0.0,
            shadow_elevation: 0.0,
            border: None,
            modifier: Modifier::new(),
            interaction: SurfaceInteraction::None,
            enabled: true,
            interaction_source: None,
        }
    }

    /// Surface shape (also the shadow/clip shape).
    pub fn shape(mut self, shape: impl Into<Shape>) -> Self {
        self.shape = shape.into();
        self
    }

    /// Background color. Defaults to `theme.surface` when unset (Compose defaults to `MaterialTheme.colorScheme.surface`).
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Content color (passed down to Text/Icon as the default color). When unset it matches by theme:
    /// `color == theme.surface` → `on_surface`, otherwise the upper-level value is kept (Compose semantics).
    pub fn content_color(mut self, color: Color) -> Self {
        self.content_color = Some(color);
        self
    }

    /// Tonal elevation (only affects the surface color overlay; winia's simplified version keeps the field for now, with tonal color support to come).
    pub fn tonal_elevation(mut self, elevation: f32) -> Self {
        self.tonal_elevation = elevation;
        self
    }

    /// Shadow elevation (aligns with Compose `shadowElevation` — lifted to a graphics-layer shadow).
    pub fn shadow_elevation(mut self, elevation: f32) -> Self {
        self.shadow_elevation = elevation;
        self
    }

    /// Border (aligns with Compose `border: BorderStroke?`).
    pub fn border(mut self, border: SurfaceBorder) -> Self {
        self.border = Some(border);
        self
    }

    /// Appends a user modifier (outer layer; can override default styling).
    pub fn modifier(mut self, modifier: Modifier) -> Self {
        self.modifier = self.modifier.then(modifier);
        self
    }

    /// Whether enabled (default true). Aligns with Compose `enabled` — no interaction response when disabled;
    /// Surface itself has no disabled container color variant (visuals are handled by the caller).
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Clickable Surface (models Compose `Surface(onClick=...)` — the clickable overload).
    pub fn on_click(mut self, cb: impl Fn() + Send + Sync + 'static) -> Self {
        self.interaction = SurfaceInteraction::Click(Arc::new(cb));
        self
    }

    /// Selectable Surface (models Compose `Surface(selected, onClick=...)` — the selectable overload).
    pub fn selectable(
        mut self,
        selected: bool,
        on_click: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        self.interaction = SurfaceInteraction::Select {
            selected,
            on_click: Arc::new(on_click),
        };
        self
    }

    /// Toggleable Surface (models Compose `Surface(checked, onCheckedChange=...)` — the toggleable overload).
    pub fn toggleable(
        mut self,
        checked: bool,
        on_checked_change: impl Fn(bool) + Send + Sync + 'static,
    ) -> Self {
        let state = if checked {
            ToggleableState::On
        } else {
            ToggleableState::Off
        };
        let cb = Arc::new(move |s: ToggleableState| {
            on_checked_change(s == ToggleableState::On);
        });
        self.interaction = SurfaceInteraction::Toggle {
            checked: state,
            on_checked_change: cb,
        };
        self
    }

    /// Injects an interaction source (None = remembered internally at build time — aligns with Compose's optional injection).
    pub fn interaction_source(mut self, source: MutableInteractionSource) -> Self {
        self.interaction_source = Some(source);
        self
    }

    /// Builds the Surface.
    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx, content: impl FnOnce(&mut ComposeCtx)) {
        // `enabled` only switches the interaction branch (no numeric modifier
        // change), so declare it — same closure-invisible class as
        // TextField::read_only (see text_field.rs build).
        ctx.changed(&self.enabled);
        let key = ctx.next_key();
        let theme = crate::theme::WiniaTheme::colors();
        let shape = self.shape;
        // Default background = theme.surface (Compose's default `colorScheme.surface`).
        let base_color = self.color.unwrap_or(theme.surface);
        // Tonal overlay (Compose's `ColorScheme.applyTonalElevation` / `surfaceColorAtElevation`):
        // `surface_tint` is blended over the background by elevation **only when the background is
        // exactly `theme.surface` and the tonal switch is on** (`ColorScheme.kt:1540-1543`,
        // `:1125-1129`). A background that is not `surface` — a dialog's `surfaceContainerHigh`,
        // say — is left untinted: that is Compose's behaviour, and it is also why `AlertDialog`
        // passing `tonalElevation` is a no-op.
        //
        // The elevation that decides the alpha is the ABSOLUTE one, not this surface's own: Compose
        // sums the ancestors first (`LocalAbsoluteTonalElevation.current + tonalElevation`, then
        // `provides` for the subtree — `Surface.kt:106,109` and the same three lines in the other
        // overloads at `:211`、`:317`、`:424`). The stated reason is `Surface.kt:146-150`: a Surface
        // must never look LESS raised than its ancestors. Tinting from the local value instead made
        // every nested surface in a stack read as flat as its parent.
        let absolute_elevation =
            crate::theme::WiniaTheme::absolute_tonal_elevation() + self.tonal_elevation;
        // The gate is the COLOUR and the switch, never this surface's own elevation. Compose's
        // `applyTonalElevation` has no elevation term at all (`ColorScheme.kt:1540-1543`) — the only
        // zero-guard is inside `surfaceColorAtElevation` (`ColorScheme.kt:1126`, `if (elevation == 0.dp)
        // return surface`), and `Surface.kt:106` hands it the ABSOLUTE number. Testing the local value
        // here therefore left a `Surface(0)` nested in a `Surface(3)` flat while Compose tints it, which
        // is precisely what `Surface.kt:146-150` says the local exists to prevent.
        let color = tonal_background(theme, base_color, self.tonal_elevation);
        // Content color: an explicit value wins; otherwise match by theme — color==theme.surface→on_surface,
        // otherwise keep the upper-level content_color() (Compose semantics: non-standard colors inherit the parent Surface's content color).
        // NOTE: the test uses base_color (the original color before tint), consistent with Compose's
        // `applyTonalElevation` — it also compares the passed-in backgroundColor.
        let content_color = self.content_color.unwrap_or_else(|| {
            if base_color == theme.surface {
                theme.on_surface
            } else {
                crate::theme::WiniaTheme::content_color()
            }
        });
        let shadow_elevation = self.shadow_elevation;
        // Interaction source: externally injected or remembered internally (aligns with Compose Surface's optional injection — same convention as Card,
        // a display-only Surface also remembers an empty source, at negligible cost).
        let interaction = self
            .interaction_source
            .unwrap_or_else(|| ctx.remember(MutableInteractionSource::new).get());

        // Compose `Modifier.surface` (the core reusable chain): shadow → border → background → clip.
        // - shadow: only when shadow_elevation > 0, a graphics_layer shadow (aligns with Compose `graphicsLayer{shadowElevation, clip=false}`)
        // - border：`border(width, color, shape)`
        // - background：`background(color, shape)`
        // - clip：`clip(shape)`
        let mut modifier = Modifier::new();
        if shadow_elevation > 0.0 {
            modifier = modifier.graphics_layer(move || crate::graphics::GraphicsLayerParams {
                shadow_elevation,
                shadow_shape: Some(shape),
                ..Default::default()
            });
        }
        if let Some(b) = self.border {
            modifier = modifier.border(b.width, b.color, shape);
        }
        modifier = modifier.background(color, shape);
        modifier = modifier.clip(shape);

        // Interaction overloads: enabled and not display-only → clickable_with_source + ripple (clipped by the container shape).
        // Callback dispatch: Click→on_click; Select→flip selected then on_click; Toggle→flip checked then on_checked_change.
        // Aligned with Compose: selectable/toggleable flip selected/checked on click and call back.
        let may_interact = self.enabled && !matches!(self.interaction, SurfaceInteraction::None);
        if may_interact {
            match &self.interaction {
                SurfaceInteraction::Click(cb) => {
                    let cb = cb.clone();
                    modifier = modifier.clickable_with_source(&interaction, move || cb());
                }
                SurfaceInteraction::Select { selected, on_click } => {
                    let selected = *selected;
                    let on_click = on_click.clone();
                    modifier = modifier.clickable_with_source(&interaction, move || {
                        // Compose selectable: the state is held externally after the click; here only onClick is called back
                        let _ = selected;
                        on_click();
                    });
                }
                SurfaceInteraction::Toggle {
                    checked,
                    on_checked_change,
                } => {
                    let checked = *checked;
                    let cb = on_checked_change.clone();
                    modifier = modifier.clickable_with_source(&interaction, move || {
                        let next = if checked == ToggleableState::On {
                            ToggleableState::Off
                        } else {
                            ToggleableState::On
                        };
                        cb(next);
                    });
                }
                SurfaceInteraction::None => {}
            }
            modifier = modifier.ripple_with_shape(&interaction, content_color, true, shape);
        }

        // Append the user modifier (outer layer)
        modifier = modifier.then(self.modifier);

        // The content closure is a composition scope; layout strategy = BoxLayout (models Compose Box).
        // Box has no direction parameter (stacked layering — children share the space); Direction is handled at the modifier layer.
        // Compose's Surface is a Box with `propagateMinConstraints = true` (`Surface.kt:132`,
        // `:266`, `:401`, `:537`), which is why a forced size on a Surface reaches its content
        // (that is what makes a Compose button widen with its box).
        match ctx.start_restartable_group(
            key,
            modifier,
            crate::layout::BoxLayout::new().propagate_min_constraints(true),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                // Content color passed down (the LocalContentColor equivalent — the future default color for Text/Icon)
                crate::theme::WiniaTheme::with_content_color(content_color, ctx, |ctx| {
                    // And the absolute elevation down with it, so a nested Surface tints from the sum
                    // rather than from its own number alone (`Surface.kt:109`).
                    crate::theme::WiniaTheme::with_absolute_tonal_elevation(
                        absolute_elevation,
                        ctx,
                        |ctx| {
                            content(ctx);
                        },
                    );
                });
            }
        }
        ctx.end_restartable_group();
    }
}

impl Default for Surface {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Constraints;
    use crate::runtime::composer::Composer;
    use crate::theme::{ThemeColors, WiniaTheme};

    /// Compose a surface under `theme` (and optionally with the tonal toggle) and return the colour its
    /// background modifier actually resolves to — the painted value, read through the same
    /// `Background { color }`, which the renderer evaluates (`render.rs`).
    fn painted_background(
        theme: ThemeColors,
        tonal_enabled: bool,
        build: impl FnOnce(&mut ComposeCtx) -> Surface,
    ) -> Color {
        let mut composer = Composer::new();
        composer.compose(|ctx| {
            WiniaTheme::with_theme(theme, ctx, |ctx| {
                WiniaTheme::with_tonal_elevation_enabled(tonal_enabled, ctx, |ctx| {
                    build(ctx).build(ctx, |_| {});
                });
            });
        });
        composer.layout(Constraints::new(0.0, 400.0, 0.0, 300.0));
        composer
            .arena_nodes()
            .iter()
            .find_map(|node| {
                node.modifier.elements().iter().find_map(|el| match el {
                    crate::modifier::ModifierElement::Background { color, .. } => {
                        Some(color.eval())
                    }
                    _ => None,
                })
            })
            .expect("a surface paints a background")
    }

    /// Compose's published alphas, from `alpha = ((4.5·ln(elev+1)) + 2) / 100` over the
    /// `ElevationTokens` levels (`ElevationTokens.kt:24-29`, Level0 at `:24` through Level5 at `:29`).
    fn compose_alpha(elevation: f32) -> f32 {
        ((4.5 * (elevation + 1.0).ln()) + 2.0) / 100.0
    }

    /// Every background the tree paints, outermost first — the same read as [`painted_background`], for
    /// the cases where there is more than one surface and they are not interchangeable.
    fn painted_backgrounds(
        theme: ThemeColors,
        tonal_enabled: bool,
        build: impl FnOnce(&mut ComposeCtx),
    ) -> Vec<Color> {
        let mut composer = Composer::new();
        composer.compose(|ctx| {
            WiniaTheme::with_theme(theme, ctx, |ctx| {
                WiniaTheme::with_tonal_elevation_enabled(tonal_enabled, ctx, |ctx| build(ctx));
            });
        });
        composer.layout(Constraints::new(0.0, 400.0, 0.0, 300.0));
        composer
            .arena_nodes()
            .iter()
            .filter_map(|node| {
                node.modifier.elements().iter().find_map(|el| match el {
                    crate::modifier::ModifierElement::Background { color, .. } => {
                        Some(color.eval())
                    }
                    _ => None,
                })
            })
            .collect()
    }

    /// A nested Surface tints from the SUM of its ancestors' elevations, not from its own number alone
    /// (`Surface.kt:106,109`; the reason is at `:146-150` — a Surface must never look less raised than
    /// its ancestors). Reading the local value made a 3dp-inside-3dp surface paint the same 8.24% as
    /// its parent, which is to say it looked perfectly flat.
    #[test]
    fn a_nested_surface_tints_from_its_ancestors_elevation_too() {
        let theme = ThemeColors::default_light();
        let backgrounds = painted_backgrounds(theme.clone(), true, |ctx| {
            Surface::new().tonal_elevation(3.0).build(ctx, |ctx| {
                Surface::new().tonal_elevation(3.0).build(ctx, |_| {});
            });
        });
        assert_eq!(
            backgrounds.len(),
            2,
            "both surfaces paint, got {backgrounds:?}"
        );
        assert_eq!(
            backgrounds[0],
            theme
                .surface
                .overlay(theme.surface_tint, compose_alpha(3.0)),
            "the outer surface is unchanged — nothing above it"
        );
        assert_eq!(
            backgrounds[1],
            theme
                .surface
                .overlay(theme.surface_tint, compose_alpha(6.0)),
            "the inner surface adds its 3dp to the outer's, so it reads 6dp and not 3dp"
        );
        assert_ne!(
            backgrounds[1], backgrounds[0],
            "a nested surface that paints exactly its parent's tint is the bug"
        );

        // Three deep, to show it is a sum rather than a two-level special case.
        let deep = painted_backgrounds(theme.clone(), true, |ctx| {
            Surface::new().tonal_elevation(1.0).build(ctx, |ctx| {
                Surface::new().tonal_elevation(1.0).build(ctx, |ctx| {
                    Surface::new().tonal_elevation(1.0).build(ctx, |_| {});
                });
            });
        });
        assert_eq!(deep.len(), 3, "all three paint, got {deep:?}");
        for (depth, painted) in deep.iter().enumerate() {
            let elevation = depth as f32 + 1.0;
            assert_eq!(
                *painted,
                theme
                    .surface
                    .overlay(theme.surface_tint, compose_alpha(elevation)),
                "surface {depth} should read {elevation}dp"
            );
        }

        // And a surface that adds NOTHING of its own still inherits what is above it. This is the case
        // the gate used to get wrong: it tested this surface's own elevation, so a `tonal_elevation(0)`
        // child of a `tonal_elevation(3)` parent painted flat while Compose tints it — the one shape
        // where "local" and "absolute" disagree.
        let zero_child = painted_backgrounds(theme.clone(), true, |ctx| {
            Surface::new().tonal_elevation(3.0).build(ctx, |ctx| {
                Surface::new().tonal_elevation(0.0).build(ctx, |_| {});
            });
        });
        assert_eq!(zero_child.len(), 2, "both paint, got {zero_child:?}");
        assert_eq!(
            zero_child[1], zero_child[0],
            "a surface that declares no elevation of its own still reads its parent's 3dp"
        );
        assert_eq!(
            zero_child[1],
            theme
                .surface
                .overlay(theme.surface_tint, compose_alpha(3.0)),
            "and that is the 3dp tint, not a flat surface"
        );

        // The converse still holds: with nothing above it, an absolute elevation of zero is a no-op,
        // which is what `ColorScheme.kt:1126` does the deciding for.
        let zero_root = painted_backgrounds(theme.clone(), true, |ctx| {
            Surface::new().tonal_elevation(0.0).build(ctx, |_| {});
        });
        assert_eq!(
            zero_root,
            vec![theme.surface],
            "a lone 0dp surface paints plain surface"
        );
    }

    #[test]
    fn a_surface_at_a_tonal_elevation_is_tinted_toward_the_surface_tint() {
        // Level2 = 3dp (`ElevationTokens.kt:26`), which is the menu's own shadow elevation.
        let theme = ThemeColors::default_light();
        let level = 3.0f32;
        let painted = painted_background(theme.clone(), true, |_| {
            Surface::new().tonal_elevation(level)
        });
        assert_eq!(
            painted,
            theme
                .surface
                .overlay(theme.surface_tint, compose_alpha(level)),
            "Level2 tints surface by the formula's alpha"
        );
        // And the formula is the documented one, not just self-consistent: 3dp lands at 8.24%.
        assert!(
            (compose_alpha(level) - 0.0824).abs() < 0.0005,
            "the Level2 alpha is ~8.24%, got {}",
            compose_alpha(level)
        );
        assert_ne!(
            painted, theme.surface,
            "a tinted surface differs from plain surface"
        );
    }

    #[test]
    fn tonal_elevation_does_nothing_when_the_color_is_not_surface() {
        // Compose's `applyTonalElevation` gate (`ColorScheme.kt:1542`): only a background that IS
        // `surface` is tinted. This is why an AlertDialog — whose container is
        // `surfaceContainerHigh` — gains nothing from a `tonalElevation`.
        let theme = ThemeColors::default_light();
        for color in [
            theme.surface_container_high,
            theme.surface_container_highest,
            theme.primary,
        ] {
            let painted = painted_background(theme.clone(), true, |_| {
                Surface::new().color(color).tonal_elevation(3.0)
            });
            assert_eq!(
                painted, color,
                "a non-surface background is left alone (Compose does the same)"
            );
        }
    }

    #[test]
    fn zero_elevation_and_the_tonal_switch_both_leave_the_color_alone() {
        let theme = ThemeColors::default_light();

        let plain = painted_background(theme.clone(), true, |_| Surface::new());
        assert_eq!(plain, theme.surface, "no elevation leaves surface as it is");

        let zero = painted_background(theme.clone(), true, |_| Surface::new().tonal_elevation(0.0));
        assert_eq!(zero, theme.surface, "an explicit zero is the same as none");

        let off = painted_background(theme.clone(), false, |_| {
            Surface::new().tonal_elevation(3.0)
        });
        assert_eq!(
            off, theme.surface,
            "LocalTonalElevationEnabled = false suppresses the tint for the subtree"
        );
    }

    #[test]
    fn an_explicit_content_colour_still_follows_the_untinted_base_colour() {
        // The content-colour rule compares the BASE colour (`color == surface`), not the tinted one, so
        // raising the elevation does not silently change the content colour a surface hands down.
        let theme = ThemeColors::default_light();
        let mut composer = Composer::new();
        composer.compose(|ctx| {
            WiniaTheme::with_theme(theme.clone(), ctx, |ctx| {
                Surface::new().tonal_elevation(3.0).build(ctx, |ctx| {
                    assert_eq!(
                        WiniaTheme::content_color(),
                        theme.on_surface,
                        "a tinted surface still provides on_surface"
                    );
                });
            });
        });
        composer.layout(Constraints::new(0.0, 400.0, 0.0, 300.0));
    }

    #[test]
    fn the_tint_reaches_the_rendered_pixels() {
        // The modifier assertions above read what the surface ASKED for. This one reads what it PAINTS:
        // a 100x100 tinted surface rendered at its centre, against the same surface flat, so the two
        // differ by exactly the tint's alpha ramp and not by anything the layout did.
        use skia_safe::{Color as SkColor, surfaces};

        fn centre_pixel(theme: ThemeColors, tonal_enabled: bool, elevation: f32) -> (u8, u8, u8) {
            let mut composer = Composer::new();
            composer.compose(|ctx| {
                WiniaTheme::with_theme(theme, ctx, |ctx| {
                    WiniaTheme::with_tonal_elevation_enabled(tonal_enabled, ctx, |ctx| {
                        Surface::new()
                            .modifier(Modifier::new().size(100.0, 100.0))
                            .tonal_elevation(elevation)
                            .build(ctx, |_| {});
                    });
                });
            });
            composer.layout(Constraints::new(0.0, 400.0, 0.0, 300.0));
            let mut surface = surfaces::raster_n32_premul((400, 300)).expect("surface");
            let canvas = surface.canvas();
            canvas.clear(SkColor::TRANSPARENT);
            let root = composer.layout_root_idx().expect("root");
            crate::render::render(composer.arena_nodes(), root, canvas);
            let pixmap = surface.peek_pixels().expect("pixmap");
            let px: &[[u8; 4]] = pixmap.pixels::<[u8; 4]>().expect("pixels");
            let p = px[50 * 400 + 50];
            // `raster_n32_premul` is BGRA in memory — read it back as RGB (the convention the other
            // ui pixel tests use, e.g. `badge.rs:423`).
            (p[2], p[1], p[0])
        }

        let theme = ThemeColors::default_light();
        let flat = centre_pixel(theme.clone(), true, 0.0);
        let tinted = centre_pixel(theme.clone(), true, 3.0);
        let suppressed = centre_pixel(theme.clone(), false, 3.0);

        assert_eq!(flat, (theme.surface.r, theme.surface.g, theme.surface.b));
        assert_ne!(tinted, flat, "the elevation tints the painted pixels");
        assert_eq!(
            suppressed, flat,
            "and the tonal switch puts them back to flat surface"
        );
        // The ramp: each channel moves from surface toward surface_tint by the formula's alpha. Compared
        // with a small tolerance because this reads the RASTERISER's output — Skia composites in
        // premultiplied space and rounds there, while `Color::overlay` is the exact float lerp the
        // modifier carries (asserted exactly in the test above). One unit of drift is expected.
        let alpha = compose_alpha(3.0);
        for (flat_c, tint_c, tinted_c, name) in [
            (theme.surface.r, theme.surface_tint.r, tinted.0, "r"),
            (theme.surface.g, theme.surface_tint.g, tinted.1, "g"),
            (theme.surface.b, theme.surface_tint.b, tinted.2, "b"),
        ] {
            let expected = (flat_c as f32 * (1.0 - alpha) + tint_c as f32 * alpha).round() as i32;
            assert!(
                (tinted_c as i32 - expected).abs() <= 1,
                "channel {name} ramps from surface toward surface_tint at alpha {alpha}: \
                 expected ~{expected}, painted {}",
                tinted_c
            );
        }
    }
}
