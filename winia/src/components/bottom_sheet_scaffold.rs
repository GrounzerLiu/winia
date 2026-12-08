//! `BottomSheetScaffold` — a persistent bottom panel that drags out to show more, mirroring
//! Compose's `BottomSheetScaffold`.
//!
//! Differences from [`crate::components::bottom_sheet::ModalBottomSheet`]:
//! - **Not a popup**: part of the host's layout (always present), no `Overlay`, no scrim, and
//!   the page stays visible.
//! - **Peek height**: `sheetPeekHeight` (56dp by default) sets how much shows when collapsed —
//!   `PartiallyExpanded at layoutH - peek`, `Expanded at layoutH - sheetH`.
//! - **Shares its three states with the modal**: the same `SheetState`
//!   (`Hidden`/`PartiallyExpanded`/`Expanded`); the scaffold starts `PartiallyExpanded`
//!   (peeking), the modal starts `Hidden`.
//!
//! Layout (mirrors `BottomSheetScaffoldLayout`):
//! - A fill-max-size root built by `build_container` with `ScaffoldStackPolicy` (a `BoxLayout` plus the anchor
//!   step); the page at the bottom of it, the sheet above it, pinned to the bottom edge by its `offset_y`.
//! - The anchors are computed inside that stack's OWN layout, by `ScaffoldStackPolicy`, from the height the
//!   layout was handed (`constraints.max_height` — Compose's `val layoutHeight = constraints.maxHeight`,
//!   `:272-277`), plus `peekPx` from `sheetPeekHeight` used as a LOGICAL length (one dp is one logical px —
//!   see `Dp::to_logical`) and `sheetH` as measured. A scaffold nested in a box that is not the window
//!   therefore anchors from its own box; the window height is only the pre-layout fallback the snackbar rule
//!   starts from.
//! - Dragging: `on_drag`/`drag_end` feed `SheetState` directly.
//!
//! Differences from Compose (audited against `material3/BottomSheetScaffold.kt`, 494 lines):
//! - The settle is a 250 ms `EaseOutCubic` tween. Compose settles with the motion scheme's `DefaultSpatial`
//!   spring and expands/shows with the same token (`:238-240`). A tween cannot overshoot, which is why
//!   Compose's `verticalScaleUp`/`verticalScaleDown` (`:461-492`, a drawing-layer scale that hides the gap a
//!   bouncy settle leaves between the sheet's bottom edge and the screen edge) has no counterpart here — it
//!   becomes necessary the moment the settle turns into a spring.
//! - The `Expanded` anchor's condition is `sheetH != 0`, where Compose uses `sheetH != peekPx`
//!   (`BottomSheetScaffold.kt:282`); the two agree for any content taller than the peek, and keeping the anchor
//!   when it COINCIDES with the partial one (short content, `peekPx == sheetH`) is deliberate: the two positions
//!   are then the same, so the value is what keeps `expand()` from silently doing nothing. Compose does not have
//!   to decide that tie at all — with `sheetH == peekPx` it never adds the `Expanded` anchor — and where it does
//!   have candidates at one offset its `closestAnchor` KDoc says "this will be the last anchor of the candidates
//!   at this offset" (`foundation/AnchoredDraggable.kt:571-575`, implemented with `distance <= minDistance` at
//!   `:1620-1631`), so a tie there resolves towards the later anchor. Measured: `update_anchors_scaffold(720,
//!   56, 56)` puts both anchors at 664 and leaves the value at `PartiallyExpanded`.
//! - The anchors skip `Hidden` for the state the scaffold creates itself, as
//!   `rememberStandardBottomSheetState(skipHiddenState = true)` does (`:207-215`); a caller-provided state
//!   decides for itself, exactly like the two `remember…SheetState` helpers.
//! - `sheetPeekHeight` is applied as a `min_height`, where Compose uses `requiredHeightIn(min = …)`
//!   (`:262-264`) — Compose's form wins even when the incoming maximum is smaller.
//! - `topBar` and the snackbar host are slots here too (`top_bar`, `snackbar`). Structurally the page is a
//!   Column whose body is weighted: the bar takes its natural height and the body gets the rest, which is
//!   Compose's `bodyConstraints = looseConstraints.copy(maxHeight = layoutHeight - topBarHeight)` (`:427-431`)
//!   expressed with the tools winia's layout has instead of a dedicated `Layout` pass. The snackbar follows
//!   Compose's placement rule — centred, just above the sheet while it is partially expanded and on the
//!   bottom edge otherwise (`:441-446`) — but its own height comes from the PREVIOUS frame, so the first
//!   frame of a snackbar's life places it by its bottom edge (Compose measures every child before placing
//!   any).
//! - `sheetShape` and the composable `sheetDragHandle` are supported (`sheet_shape`,
//!   `sheet_drag_handle_content`). An explicit shape is used as given — the flattening winia does when the
//!   sheet fills the screen applies only to the built-in one, Compose's scaffold using its shape as given.
//! - `content` receives no `PaddingValues`: Compose hands the caller `PaddingValues(bottom = sheetPeekHeight)`
//!   (`:143`) and lets it apply the padding, while winia applies the same inset itself.
//! - The drag handle's `semantics` actions (expand/collapse/dismiss, `:350-385`) are not ported; the click
//!   behaviour is.

use crate::components::sheet_state::{SheetState, SheetValue};
use crate::composable;
use crate::graphics::{Color, Shape};
use crate::layout::node::ContentAlignment;
use crate::modifier::Modifier;
use crate::runtime::composer::ComposeCtx;
use crate::runtime::state::State;
use crate::unit::Dp;

pub const SCAFFOLD_SHEET_PEEK_HEIGHT: Dp = Dp(56.0);
pub const SCAFFOLD_SHEET_SHAPE_RADIUS: f32 = 28.0;
/// Compose's `DragHandleVerticalPadding` (`SheetDefaults.kt:543`).
pub const SCAFFOLD_DRAG_HANDLE_VERTICAL_PADDING: f32 = 22.0;

// ═══════════════════════════════════════════════════════════
// Colours and styling (`docs/component-authoring.md` §6.1)
// ═══════════════════════════════════════════════════════════

/// The three colours this scaffold derives from theme roles.
///
/// It had no colour set of its own, which is why a caller could only reach these through the three
/// `Option<Color>` builder fields — and the built-in drag handle had no reachable colour at all
/// (Compose's `SheetDefaults.DragHandle` takes one, `SheetDefaults.kt:576`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BottomSheetScaffoldColors {
    /// The sheet panel's fill — `SheetBottomTokens.DockedContainerColor` = `SurfaceContainerLow`.
    pub sheet_container: Color,
    /// The colour the panel's content inherits — Compose's
    /// `contentColorFor(sheetContainerColor)`, so it is derived FROM `sheet_container` and a styling
    /// that moves the fill usually wants to move this too.
    pub sheet_content: Color,
    /// The built-in drag handle — `SheetBottomTokens.DockedDragHandleColor` = `OnSurfaceVariant`.
    pub drag_handle: Color,
}

impl BottomSheetScaffoldColors {
    pub fn new(sheet_container: Color, sheet_content: Color, drag_handle: Color) -> Self {
        Self {
            sheet_container,
            sheet_content,
            drag_handle,
        }
    }

    /// A copy with some slots replaced. `None` means "keep the source value", the contract every
    /// `copy(..)` in this crate uses.
    pub fn copy(
        &self,
        sheet_container: Option<Color>,
        sheet_content: Option<Color>,
        drag_handle: Option<Color>,
    ) -> Self {
        Self {
            sheet_container: sheet_container.unwrap_or(self.sheet_container),
            sheet_content: sheet_content.unwrap_or(self.sheet_content),
            drag_handle: drag_handle.unwrap_or(self.drag_handle),
        }
    }
}

/// The mutable view a [`BottomSheetScaffoldStyling`] writes into; starts from the theme's derivation.
pub struct BottomSheetScaffoldStylingScope {
    pub theme: crate::theme::ThemeColors,
    /// Whether the palette in scope is dark (see `ButtonStylingScope::is_dark`).
    pub is_dark: bool,
    pub colors: BottomSheetScaffoldColors,
}

impl BottomSheetScaffoldStylingScope {
    /// The panel's fill. Setting it does NOT re-derive `content`, exactly as the builder's
    /// `sheet_container_color(..)` does not: a styling that moves both says so.
    pub fn sheet_container(&mut self, color: Color) {
        self.colors.sheet_container = color;
    }
    /// The colour the panel's content inherits.
    pub fn sheet_content(&mut self, color: Color) {
        self.colors.sheet_content = color;
    }
    /// The built-in drag handle's colour.
    pub fn drag_handle(&mut self, color: Color) {
        self.colors.drag_handle = color;
    }
    /// Replace the whole set at once.
    pub fn colors(&mut self, colors: BottomSheetScaffoldColors) {
        self.colors = colors;
    }
}

/// One bottom-sheet-scaffold styling, registered through
/// [`crate::components::component_styles::ComponentStyles::with`].
pub type BottomSheetScaffoldStyling =
    crate::components::component_styles::Styling<BottomSheetScaffoldStylingScope>;

/// The scaffold's colours for `theme`, with the [`BottomSheetScaffoldStyling`] in scope applied on
/// top.
///
/// This is the ONE place the theme derivation and the styling meet. `build` resolves through it, so a
/// component that called `theme.surface_container_low` directly would silently ignore every styling.
///
/// The content colour is derived from the CONTAINER first (`content_color_for`), so a styling that
/// moves only the fill leaves the content on the role that matched the old fill — the same rule the
/// builder's two independent setters carry.
pub fn bottom_sheet_scaffold_colors_with_styles(
    theme: &crate::theme::ThemeColors,
) -> BottomSheetScaffoldColors {
    let sheet_container = theme.surface_container_low;
    let mut colors = BottomSheetScaffoldColors {
        sheet_container,
        sheet_content: theme
            .content_color_for(sheet_container)
            .unwrap_or_else(|| theme.on_surface),
        drag_handle: theme.on_surface_variant,
    };
    let styles = crate::components::component_styles::current_component_styles();
    if let Some(styling) = styles.get::<BottomSheetScaffoldStyling>() {
        let mut scope = BottomSheetScaffoldStylingScope {
            theme: *theme,
            is_dark: crate::components::component_styles::palette_is_dark(theme),
            colors,
        };
        styling.apply(&mut scope);
        colors = scope.colors;
    }
    colors
}

/// Persistent bottom sheet host (models `BottomSheetScaffold`)
pub struct BottomSheetScaffold {
    sheet_state: Option<SheetState>,
    sheet_peek_height: Dp,
    sheet_shape_radius: f32,
    /// Compose's `sheetShape`: when set, it is used as-is (no flattening when the sheet fills the screen).
    sheet_shape: Option<Shape>,
    /// Compose's `sheetDragHandle` is a composable slot; this replaces the built-in handle.
    sheet_drag_handle_content: Option<Box<dyn Fn(&mut ComposeCtx)>>,
    sheet_container_color: Option<Color>,
    /// Compose's `sheetContentColor = contentColorFor(sheetContainerColor)` (`:126`).
    sheet_content_color: Option<Color>,
    /// Compose's `sheetShadowElevation = BottomSheetDefaults.Elevation` = `ElevationTokens.Level1` = 1 dp.
    sheet_shadow_elevation: Dp,
    /// Compose's `sheetTonalElevation = 0.dp` (`:127`).
    sheet_tonal_elevation: Dp,
    container_color: Option<Color>,
    sheet_swipe_enabled: bool,
    sheet_drag_handle: bool,
    sheet_max_width: Option<Dp>,
    top_bar: Option<Box<dyn Fn(&mut ComposeCtx)>>,
    snackbar: Option<Box<dyn Fn(&mut ComposeCtx)>>,
}

impl BottomSheetScaffold {
    /// Creates a new scaffold (the sheet height must be given; content and main content are passed at `build` time)
    pub fn new() -> Self {
        Self {
            sheet_state: None,
            sheet_peek_height: SCAFFOLD_SHEET_PEEK_HEIGHT,
            sheet_shape_radius: SCAFFOLD_SHEET_SHAPE_RADIUS,
            sheet_shape: None,
            sheet_drag_handle_content: None,
            sheet_container_color: None,
            sheet_content_color: None,
            sheet_shadow_elevation: Dp(1.0),
            sheet_tonal_elevation: Dp(0.0),
            container_color: None,
            sheet_swipe_enabled: true,
            sheet_drag_handle: true,
            sheet_max_width: Some(Dp(640.0)),
            top_bar: None,
            snackbar: None,
        }
    }

    pub fn sheet_state(mut self, s: SheetState) -> Self {
        self.sheet_state = Some(s);
        self
    }

    pub fn sheet_peek_height(mut self, peek: Dp) -> Self {
        self.sheet_peek_height = peek;
        self
    }

    pub fn sheet_shape_radius(mut self, r: f32) -> Self {
        self.sheet_shape_radius = r;
        self
    }

    /// Compose's `sheetShape`: an explicit shape replaces the built-in top-rounded rectangle, and with it the
    /// flattening winia does when the sheet fills the screen (Compose's scaffold uses the shape as given).
    pub fn sheet_shape(mut self, s: Shape) -> Self {
        self.sheet_shape = Some(s);
        self
    }

    /// Compose's `sheetDragHandle` slot: this replaces the built-in 32x4 handle. `sheet_drag_handle(false)`
    /// removes the handle entirely, and a slot takes precedence over it.
    pub fn sheet_drag_handle_content(mut self, f: impl Fn(&mut ComposeCtx) + 'static) -> Self {
        self.sheet_drag_handle_content = Some(Box::new(f));
        self
    }

    pub fn sheet_container_color(mut self, c: Color) -> Self {
        self.sheet_container_color = Some(c);
        self
    }

    /// The sheet's content colour. Unset, it is derived from the container colour the way Compose's
    /// `contentColorFor(sheetContainerColor)` does — a scheme container maps to its paired content colour
    /// (`surfaceContainerLow -> onSurface`, `primary -> onPrimary`, …) and anything else falls back to the
    /// ambient content colour.
    pub fn sheet_content_color(mut self, c: Color) -> Self {
        self.sheet_content_color = Some(c);
        self
    }

    /// The sheet's shadow elevation (Compose's `sheetShadowElevation`, 1 dp by default = `ElevationTokens`
    /// `Level1`). Zero removes the shadow.
    pub fn sheet_shadow_elevation(mut self, e: Dp) -> Self {
        self.sheet_shadow_elevation = e;
        self
    }

    /// The sheet's tonal elevation (Compose's `sheetTonalElevation`, 0 by default). Only applies when the
    /// container colour IS the scheme's `surface`, which is Compose's `surfaceColorAtElevation` rule, and
    /// only while the theme's tonal-elevation switch is on.
    pub fn sheet_tonal_elevation(mut self, e: Dp) -> Self {
        self.sheet_tonal_elevation = e;
        self
    }

    /// Overall background color (aligns with Compose `BottomSheetScaffold(containerColor)` — sits under the main content).
    pub fn container_color(mut self, c: Color) -> Self {
        self.container_color = Some(c);
        self
    }

    pub fn sheet_swipe_enabled(mut self, v: bool) -> Self {
        self.sheet_swipe_enabled = v;
        self
    }

    pub fn sheet_drag_handle(mut self, v: bool) -> Self {
        self.sheet_drag_handle = v;
        self
    }

    /// Compose's `topBar` slot: it is measured FIRST and the body gets what is left below it
    /// (`BottomSheetScaffold.kt:427-431`, `bodyConstraints = looseConstraints.copy(maxHeight = layoutHeight
    /// - topBarHeight)`), then the bar is placed at the top and the body under it.
    pub fn top_bar(mut self, f: impl Fn(&mut ComposeCtx) + 'static) -> Self {
        self.top_bar = Some(Box::new(f));
        self
    }

    /// Compose's `snackbarHost` slot. The snackbar sits centred, just above the sheet while it is partially
    /// expanded, and on the bottom edge otherwise (`:441-446`).
    pub fn snackbar(mut self, f: impl Fn(&mut ComposeCtx) + 'static) -> Self {
        self.snackbar = Some(Box::new(f));
        self
    }

    pub fn sheet_max_width(mut self, w: Dp) -> Self {
        if w.0.is_infinite() {
            self.sheet_max_width = None;
        } else {
            self.sheet_max_width = Some(w);
        }
        self
    }

    /// #[composable] host: main content + a draggable bottom sheet
    #[composable]
    pub fn build(
        self,
        ctx: &mut ComposeCtx,
        sheet_content: impl Fn(&mut ComposeCtx) + 'static,
        content: impl FnOnce(&mut ComposeCtx) + 'static,
    ) {
        // SheetState: caller-supplied or internally remembered (starts partially peeking, aligned with the Scaffold default)
        let sheet_state = match self.sheet_state {
            Some(s) => s,
            None => ctx
                .remember(|| {
                    // Compose's `rememberStandardBottomSheetState(skipHiddenState = true)`
                    // (`BottomSheetScaffold.kt:207-215`): a standard sheet cannot be swiped off the
                    // screen — swiping down stops at the peek, and the drag handle collapses rather
                    // than hides. A caller-provided state decides for itself, as it does in Compose.
                    let s = SheetState::new(SheetValue::PartiallyExpanded);
                    s.set_skip_hidden_state(true);
                    s
                })
                .get(),
        };
        // The height this scaffold's own layout was handed, written by `ScaffoldStackPolicy` every pass — the
        // number Compose calls `layoutHeight` (`BottomSheetScaffold.kt:272-277`). `None` only before the first
        // layout, where the window height is the fallback every `on_size_changed`-driven anchor starts from.
        let measured_layout_h: crate::runtime::state::Backchannel<Option<f32>> =
            ctx.remember_backchannel(|| None);
        let peek = self.sheet_peek_height;
        let radius = self.sheet_shape_radius;
        let explicit_shape = self.sheet_shape;
        let sheet_drag_handle_content_slot = self.sheet_drag_handle_content;
        // The sheet's own color, distinct from the scaffold's: this local used to be shadowed
        // by the `container_color` below, which made `sheet_container_color()` a silent no-op
        // and painted the sheet with the scaffold's color.
        let sheet_container_color = self.sheet_container_color;
        let sheet_content_color = self.sheet_content_color;
        let sheet_shadow_elevation = self.sheet_shadow_elevation.0;
        let sheet_tonal_elevation = self.sheet_tonal_elevation.0;
        let swipe = self.sheet_swipe_enabled;
        let drag_handle = self.sheet_drag_handle;
        // sheet_max_width: aligns with Compose 640.dp centring (same semantics as Modal — a 480-wide phone fills,
        // a tablet centres at the max width). Dp(f32::INFINITY) means Unspecified, i.e. fill.
        // Same geometry as the modal sheet (and the same unit rule — see the helper).
        // Only the width: the box's centring supplies the inset now, so the padding the geometry
        // hands back is not used here (the modal sheet still applies it itself).
        let (sheet_w, _sheet_pad_x) = crate::components::bottom_sheet::sheet_panel_geometry(
            self.sheet_max_width,
            crate::layout::window_size().0,
        );
        let container_color = self.container_color;
        // The sheet's own colours, resolved once: the container (Compose's
        // `SheetBottomTokens.DockedContainerColor` = `surfaceContainerLow`), its tonal overlay, and the
        // content colour derived from it.
        //
        // Through the class helper, so a `BottomSheetScaffoldStyling` reaches all three slots. The
        // precedence stays explicit parameter > styling > theme: the two builder setters below still
        // win over the resolved set.
        let theme_for_sheet = crate::theme::WiniaTheme::colors();
        let colours = bottom_sheet_scaffold_colors_with_styles(&theme_for_sheet);
        let sheet_bg = sheet_container_color.unwrap_or(colours.sheet_container);
        let sheet_bg = if sheet_tonal_elevation > 0.0
            && sheet_bg == theme_for_sheet.surface
            && crate::theme::WiniaTheme::tonal_elevation_enabled()
        {
            // Compose's published alpha over the `ElevationTokens` levels (`ElevationTokens.kt:24-29`),
            // the same rule `Surface` applies.
            let alpha = ((4.5 * (sheet_tonal_elevation + 1.0).ln()) + 2.0) / 100.0;
            sheet_bg.overlay(theme_for_sheet.surface_tint, alpha)
        } else {
            sheet_bg
        };
        // The content colour: explicit parameter > styling > the theme's `contentColorFor(sheet_bg)`.
        //
        // The theme derivation has to run against the FINAL `sheet_bg` (the tonal overlay above can
        // move it), which is why it is not simply `colours.sheet_content`. `colours.sheet_content`
        // already carries the styling, so the two are told apart by asking whether the styling moved
        // that slot: when it did not, this falls back to the original derivation exactly.
        let themed_content = theme_for_sheet
            .content_color_for(sheet_bg)
            .unwrap_or_else(crate::theme::WiniaTheme::content_color);
        let unstyled_default = theme_for_sheet
            .content_color_for(theme_for_sheet.surface_container_low)
            .unwrap_or_else(crate::theme::WiniaTheme::content_color);
        let sheet_content_colour = sheet_content_color.unwrap_or_else(|| {
            if colours.sheet_content == unstyled_default {
                themed_content
            } else {
                colours.sheet_content
            }
        });
        // The built-in drag handle, which had no colour of its own before the styling layer.
        let drag_handle_colour = colours.drag_handle;
        // Declared before the container's group starts: a class styling is global rather than a field
        // of this builder, so without these the slot compares nothing that moved and Skips
        // (`docs/component-authoring.md` §6.1, §3.2).
        ctx.changed(&colours);
        ctx.changed(&sheet_content_colour);
        ctx.changed(&drag_handle_colour);
        ctx.changed(&container_color);

        let top_bar = self.top_bar;
        let snackbar = self.snackbar;
        // Outer Stack: main content at the bottom layer, sheet on top
        let mut root_mod = Modifier::new().fill_max_size();
        if let Some(cc) = container_color {
            // Overall background (aligns with Compose BottomSheetScaffold containerColor)
            root_mod = root_mod.background(cc, Shape::Rectangle);
        }
        // The scaffold's own box: a `Stack`'s placement rules (the sheet is a CENTRED panel — naming the centre
        // lets the box do the centring, which is direction-symmetric, so a leading-edge inset would move the
        // panel to the other edge under RTL; measured: 390 where 130 is centred in a 900-wide RTL window), plus
        // Compose's anchor step inside the layout (`val layoutHeight = constraints.maxHeight`,
        // `BottomSheetScaffold.kt:272-277`).
        let root_dir = root_mod
            .get_layout_direction()
            .unwrap_or(crate::layout::direction::current());
        // The panel's own height: reported by the sheet every time it is measured, and read by the policy's
        // anchor step and by the is-full rule below.
        let sheet_h: State<f32> = ctx.remember(|| 0.0);
        let layout_h_state: State<f32> = ctx.remember(|| 0.0);
        let anchors_input: crate::runtime::state::Backchannel<Option<(f32, f32, f32)>> =
            ctx.remember_backchannel(|| None);
        let root_policy = ScaffoldStackPolicy {
            inner: crate::layout::box_layout::BoxLayout::new()
                .content_alignment(ContentAlignment::TOP_CENTER)
                .direction(root_dir),
            sheet_state: sheet_state.clone(),
            peek_px: peek.to_logical(),
            sheet_h: sheet_h.clone(),
            measured_layout_h: measured_layout_h.clone(),
            layout_h_state: layout_h_state.clone(),
            anchors_input: anchors_input.clone(),
        };
        crate::layout::components::build_container(ctx, root_mod, root_policy, |ctx| {
            // The page: Compose measures the top bar first and gives the body what is left below it
            // (`BottomSheetScaffold.kt:427-431`). A Column with a weighted body does exactly that —
            // the bar takes its natural height, the body takes the rest — and the body keeps the peek
            // inset of `PaddingValues(bottom = sheetPeekHeight)` (`:143`).
            // Same unit rule: `padding_bottom` takes a layout length, so the dp value is
            // the logical value (the sheet's own height is reported in logical px too).
            let peek_px_pre = peek.to_logical();
            crate::layout::components::Column::new()
                .modifier(Modifier::new().fill_max_size())
                .build(ctx, |ctx| {
                    if let Some(bar) = &top_bar {
                        bar(ctx);
                    }
                    crate::layout::components::Column::new()
                        .modifier(Modifier::new().fill_max_size().layout_weight(1.0))
                        .build(ctx, |ctx| {
                            crate::layout::components::Stack::new()
                                .modifier(
                                    Modifier::new().fill_max_size().padding_bottom(peek_px_pre),
                                )
                                .build(ctx, |ctx| {
                                    content(ctx);
                                });
                        });
                });

            // Sheet: driven by offset_y, height determined by content, anchors updated in on_size_changed
            // The anchors themselves are computed in `ScaffoldStackPolicy`, from the height this
            // scaffold's own layout was handed (Compose's `layoutHeight`, `BottomSheetScaffold.kt:275-276`)
            // — that is what makes a scaffold in a box that is not the window anchor from its own box
            // (measured in `a_nested_scaffold_anchors_from_its_own_height`: the first layout's partial
            // anchor is 344 for a 400-tall box where the window's height would put it at 664).
            //
            // Read the TRACKED copy first: the rules below run in the BUILD, so they need a dependency on
            // the layout's height — the backchannel is the same number without one, and the window is the
            // frame before any layout has run.
            let tracked_h = layout_h_state.get();
            let layout_h = if tracked_h > 0.0 {
                tracked_h
            } else {
                measured_layout_h
                    .peek()
                    .unwrap_or_else(|| crate::layout::window_size().1)
            };
            let peek_px = peek.to_logical();
            // The snackbar rule reads the sheet state after the handle closure has taken a clone.
            let st_for_snackbar_snapshot = sheet_state.clone();

            let st_for_offset = sheet_state.clone();
            let is_full = sheet_h.get() >= layout_h - 1.0;
            let from = if st_for_offset.has_partially_expanded_state() {
                SheetValue::PartiallyExpanded
            } else {
                SheetValue::Hidden
            };
            let p = st_for_offset.progress(from, SheetValue::Expanded);
            let off = st_for_offset.offset();
            let cur_radius = if is_full {
                if off.is_nan() {
                    radius
                } else {
                    radius * (1.0 - p.clamp(0.0, 1.0))
                }
            } else {
                radius
            };
            let cur_shape = explicit_shape.unwrap_or(Shape::TopRoundedRect { radius: cur_radius });

            // The x/y pair must go through ONE element: `get_offset` and
            // `get_absolute_offset` both return only the FIRST element of their kind, so
            // chaining `offset_x(..).offset_y(..)` silently drops the y and pins the sheet
            // to the top of the window. `absolute_offset` rather than `offset` because the
            // x is a CENTRING inset, which is direction-independent, while a plain offset
            // mirrors its x under RTL (`layout/node.rs` placement) — that put the sheet at
            // -pad_x in RTL, with as much clipped off the left as left dead on the right.
            let sheet_mod = Modifier::new()
                .width(sheet_w)
                // At least as tall as the peek: Compose's `requiredHeightIn(min = peekHeight)` on the
                // sheet's Surface (`BottomSheetScaffold.kt:262-264`). Without it a content shorter than
                // the peek left the sheet only as tall as that content while its anchor still put the
                // TOP at `layoutHeight - peek`, so the page showed through the strip under the
                // collapsed sheet (measured: an 11 px text and a 96 px peek left an 85 px gap).
                .min_height(peek_px)
                // x = 0: the box's centre alignment owns the horizontal placement now.
                .absolute_offset(0.0, st_for_offset.offset_state())
                .shadow(
                    sheet_shadow_elevation,
                    cur_shape,
                    false,
                    Color::from_argb(40, 0, 0, 0),
                )
                .background(sheet_bg, cur_shape)
                .on_size_changed({
                    let sheet_h_for_cb = sheet_h.clone();
                    // The panel's height only: the ANCHORS belong to `ScaffoldStackPolicy`, which computes
                    // them from the height this scaffold's layout was handed. This callback used to
                    // recompute them from `window_size().1` as well, and it runs AFTER the policy (the
                    // children are measured inside it), so it put the window's answer back on top — the
                    // reason a scaffold inside a 400-tall box still anchored at 664, and why the demo's
                    // numbers never moved when the policy was introduced.
                    move |_w, h| {
                        sheet_h_for_cb.set(h);
                    }
                });

            let mut sheet_mod_with_nested = sheet_mod;
            if swipe {
                #[derive(Clone)]
                struct SheetNested {
                    st: SheetState,
                }
                impl SheetNested {
                    /// How much of `delta_y` the sheet actually took, measured as the offset's change:
                    /// `scroll_delta` clamps to the anchors' [min, max], so a sheet already at
                    /// `Expanded` consumes 0 and the list gets the rest.
                    /// `scroll_delta`, not `drag_delta`: a list scrolling inside the sheet is not a
                    /// gesture on the sheet, and marking it as one left `is_dragging` set after any
                    /// scroll that started no fling — after which a resize never moved the sheet again.
                    fn consume(st: &SheetState, delta_y: f32) -> crate::nested_scroll::ScrollDelta {
                        if delta_y == 0.0 {
                            return crate::nested_scroll::ScrollDelta::ZERO;
                        }
                        let before = st.offset();
                        st.anchored_draggable().scroll_delta(delta_y);
                        let consumed = st.offset() - before;
                        crate::nested_scroll::ScrollDelta::new(0.0, consumed)
                    }
                }
                impl crate::nested_scroll::NestedScrollConnection for SheetNested {
                    fn on_pre_scroll(
                        &self,
                        available: crate::nested_scroll::ScrollDelta,
                        source: crate::nested_scroll::NestedScrollSource,
                    ) -> crate::nested_scroll::ScrollDelta {
                        // Compose's `ConsumeSwipeWithinBottomSheetBoundsNestedScrollConnection`
                        // (`SheetDefaults.kt:454-470`): the sheet answers USER INPUT only, and only an
                        // upward delta in the pre-scroll phase. A wheel counts as user input there — it
                        // is dispatched with `NestedScrollSource.UserInput`
                        // (`MouseWheelScrollingLogic.kt:303-307`) — so an upward wheel expands the sheet
                        // first, exactly like a finger; a fling or an animation must not move it.
                        if !source.is_user_input() || available.y >= 0.0 {
                            return crate::nested_scroll::ScrollDelta::ZERO;
                        }
                        Self::consume(&self.st, available.y)
                    }
                    fn on_post_scroll(
                        &self,
                        _consumed: crate::nested_scroll::ScrollDelta,
                        available: crate::nested_scroll::ScrollDelta,
                        source: crate::nested_scroll::NestedScrollSource,
                    ) -> crate::nested_scroll::ScrollDelta {
                        if !source.is_user_input() {
                            return crate::nested_scroll::ScrollDelta::ZERO;
                        }
                        Self::consume(&self.st, available.y)
                    }
                    fn on_post_fling(
                        &self,
                        _consumed: crate::nested_scroll::ScrollVelocity,
                        available: crate::nested_scroll::ScrollVelocity,
                    ) -> crate::nested_scroll::ScrollVelocity {
                        // Fling down then release: available.y = -vy (downward → negative). Collapsing needs a positive velocity, hence the negation.
                        self.st.settle_with_velocity(-available.y);
                        crate::nested_scroll::ScrollVelocity::default()
                    }
                    fn on_pre_fling(
                        &self,
                        available: crate::nested_scroll::ScrollVelocity,
                    ) -> crate::nested_scroll::ScrollVelocity {
                        // Direction convention: dispatch passes available.y = -vy (finger up → positive).
                        // Expanding the sheet needs velocity<0, hence the negation. Drag up while not yet Expanded → settle to expanded and consume.
                        if available.y <= 0.0 {
                            return crate::nested_scroll::ScrollVelocity::default();
                        }
                        let expanded_pos = self
                            .st
                            .anchored_draggable()
                            .position_of(&SheetValue::Expanded);
                        if !expanded_pos.is_nan() && self.st.offset() <= expanded_pos {
                            return crate::nested_scroll::ScrollVelocity::default();
                        }
                        self.st.settle_with_velocity(-available.y);
                        crate::nested_scroll::ScrollVelocity {
                            x: 0.0,
                            y: available.y,
                        }
                    }
                }
                let sheet_conn = SheetNested {
                    st: sheet_state.clone(),
                };
                sheet_mod_with_nested = sheet_mod_with_nested.nested_scroll(sheet_conn);
            }
            // The whole panel is draggable (aligns with Compose BottomSheetScaffold — the entire panel Surface drags,
            // not just the handle). Background/text/blank-area drags also drive the sheet; the list area goes through the inner scroll first
            // (overlay_down hit-scroll priority, see `app.rs`); on_drag here is the fallback for non-scrolling areas.
            let s_d = sheet_state.clone();
            let s_e = sheet_state.clone();
            let sheet_mod_with_panel_drag = sheet_mod_with_nested
                .on_drag(move |_pos, (_dx, dy)| s_d.drag_delta(dy))
                .on_drag_end(move || {
                    s_e.settle_with_velocity(s_e.last_velocity());
                });
            crate::layout::components::Column::new()
                .modifier(sheet_mod_with_panel_drag)
                .build(ctx, move |ctx| {
                    // The sheet's content colour, as a scope the whole panel inherits from.
                    crate::theme::WiniaTheme::with_content_color(
                        sheet_content_colour,
                        ctx,
                        |ctx| {
                            // A caller-supplied handle replaces the built-in one, exactly as Compose's
                            // composable `sheetDragHandle` slot does.
                            if let Some(slot) = &sheet_drag_handle_content_slot {
                                slot(ctx);
                            } else if drag_handle {
                                // The handle is CLICKABLE in Compose (`StandardBottomSheet`, the
                                // `DragHandleWithTooltip { Box(Modifier.clickable { … }) }`): a click expands
                                // a peeking sheet, collapses an expanded one (or hides it when the hidden
                                // state is allowed), and shows a hidden one. `semantics` actions
                                // (expand/collapse/dismiss) are not ported — winia's semantics API has no
                                // custom-action channel yet, which the module doc records.
                                let handle_state = sheet_state.clone();
                                crate::layout::components::Row::new()
                                    .modifier(
                                        Modifier::new()
                                            .fill_max_width()
                                            // Compose's `DragHandleVerticalPadding = 22.dp`
                                            // (`SheetDefaults.kt:543`) — winia used 12, which made the collapsed
                                            // sheet 20 px shorter than Compose's.
                                            .padding_vertical(SCAFFOLD_DRAG_HANDLE_VERTICAL_PADDING)
                                            // Compose's drag handle reads `currentValue`, which is the state the
                                            // sheet's POSITION is closest to during an animation
                                            // (`AnchoredDraggableState.updateIfNeeded`), so a click mid-flight
                                            // asks for the state it is already heading to and does nothing. With
                                            // `current_value()` (which flips when the animation is requested)
                                            // the click reversed the animation instead.
                                            .clickable(move || {
                                                match handle_state.value_for_offset() {
                                                    SheetValue::Expanded => {
                                                        if handle_state.skip_hidden_state() {
                                                            handle_state.partial_expand();
                                                        } else {
                                                            handle_state.hide();
                                                        }
                                                    }
                                                    SheetValue::PartiallyExpanded => {
                                                        handle_state.expand()
                                                    }
                                                    _ => handle_state.show(),
                                                }
                                            }),
                                    )
                                    .arrangement(crate::layout::Arrangement::Center)
                                    .build(ctx, |ctx| {
                                        crate::layout::components::Stack::new()
                                            .modifier(Modifier::new().size(32.0, 4.0).background(
                                                // `SheetBottomTokens.DockedDragHandleColor` = `OnSurfaceVariant`
                                                // (winia painted it with `outline_variant`, a dimmer token).
                                                // Resolved with the rest of the colours, so a class styling
                                                // reaches the handle — Compose's `SheetDefaults.DragHandle`
                                                // takes a `color` for the same reason (`SheetDefaults.kt:576`).
                                                drag_handle_colour,
                                                Shape::RoundedRect { corner_radius: 2.0 },
                                            ))
                                            .build(ctx, |_| {});
                                    });
                            }
                            sheet_content(ctx);
                        },
                    );
                });

            // The snackbar: centred, just above the sheet while it is partially expanded, on the bottom
            // edge otherwise — Compose's rule (`BottomSheetScaffold.kt:441-446`). Compose knows the
            // snackbar's height because its layout measures every child before placing any; here the
            // height is remembered from the previous frame, so the first frame of a snackbar's life
            // places it by its bottom edge. The rule reads the state that drives the sheet, so it
            // re-runs as the sheet moves.
            if let Some(host) = &snackbar {
                let snack_h: State<f32> = ctx.remember(|| 0.0);
                // Compose's rule reads `currentValue` (`BottomSheetScaffold.kt:441-446`), which during an
                // animation is the state the sheet's POSITION is closest to — so the snackbar stays on the
                // panel's top edge until the panel has actually travelled past the midpoint between two
                // anchors. `current_value()` flips at the request instead, which put the snackbar on the
                // window's bottom edge while the panel was still where it started (measured: panel at
                // 663.7 of 664 while the snackbar had already moved).
                //
                // The offset is resolved AT LAYOUT TIME from the height the slot has just measured, instead
                // of from a value read in this build. Reading it here left the placement on the first
                // frame's value (0, before the slot had ever been measured) with nothing to re-run this
                // build afterwards — traced `h=96 y=528` here while the DRAWN card sat at the panel's top
                // edge, confirmed by a pixel probe. The slot is measured and placed in the same pass, so the
                // fresh height is available by placement time.
                let snack_h_for_offset = snack_h.clone();
                let st_for_offset = st_for_snackbar_snapshot.clone();
                // The scaffold's own height comes from the policy, which writes it before measuring the
                // children — so this closure reads the CURRENT pass's number (traced: `h=0 y=624` on the
                // first frames, `h=96 y=528` once the slot measured 96, `h=96 y=408` as the sheet moved),
                // and takes the window only until the first layout has run.
                let h_for_offset = measured_layout_h.clone();
                let y = move || {
                    let h_self = h_for_offset.peek().unwrap_or(layout_h);
                    match st_for_offset.value_for_offset() {
                        SheetValue::PartiallyExpanded => {
                            st_for_offset.offset() - snack_h_for_offset.get()
                        }
                        _ => h_self - snack_h_for_offset.get(),
                    }
                };
                let snack_mod = Modifier::new().absolute_offset(0.0, y).on_size_changed({
                    let h = snack_h.clone();
                    move |_w, height| h.set(height)
                });
                crate::layout::components::Stack::new()
                    .modifier(snack_mod)
                    .build(ctx, |ctx| {
                        host(ctx);
                    });
            }
        });
    }
}

/// The scaffold's own box: `BoxLayout`'s placement rules, plus Compose's anchor step run INSIDE the layout
/// with the height that layout was handed.
///
/// Compose's scaffold computes its anchors in its layout lambda — `val layoutHeight = constraints.maxHeight`
/// (`BottomSheetScaffold.kt:272-277`) — and returns them together with the anchor the sheet keeps. Doing the same
/// here is what makes a scaffold nested in another one (the demo sits in the settings shell's `Scaffold`, which
/// spends 64 px on a top bar) anchor from its own box instead of the window: measured in
/// `a_nested_scaffold_anchors_from_its_own_height`, the partial anchor landed on 664 (720 minus the peek) where
/// its own 656 px box puts it at 600.
///
/// The height is written to a `Backchannel` BEFORE the children are measured, so the snackbar's offset closure
/// — which runs while the children are measured — sees the same pass's number rather than a frame-old one.
#[derive(Clone)]
struct ScaffoldStackPolicy {
    /// The placement rules the scaffold's root `Stack` always had: measure every child with the incoming
    /// constraints, size to the largest, and place each by the content alignment.
    inner: crate::layout::box_layout::BoxLayout,
    sheet_state: SheetState,
    peek_px: f32,
    sheet_h: State<f32>,
    measured_layout_h: crate::runtime::state::Backchannel<Option<f32>>,
    /// The same height as a tracked `State`, for the build-time rules (see the set site).
    layout_h_state: State<f32>,
    /// The last `(layout height, peek, panel height)` the anchors were computed for, so a pass that changes
    /// none of them does not re-target the sheet.
    anchors_input: crate::runtime::state::Backchannel<Option<(f32, f32, f32)>>,
}

impl std::fmt::Debug for ScaffoldStackPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ScaffoldStackPolicy")
    }
}

impl crate::layout::node::MeasurePolicy for ScaffoldStackPolicy {
    fn measure(
        &self,
        nodes: &mut Vec<crate::layout::node::LayoutNode>,
        policies: &[Box<dyn crate::layout::node::MeasurePolicy>],
        children: &[usize],
        constraints: crate::layout::Constraints,
    ) -> (crate::unit::Size, Vec<crate::layout::node::Placement>) {
        // Bounded means below the `f32::MAX` sentinel too: a scroll container hands its content
        // `f32::MAX`, and `is_finite()` accepts it, which would put the anchors 3.4e38 apart.
        let layout_h = if constraints.max_height < f32::MAX {
            constraints.max_height
        } else {
            crate::layout::window_size().1
        };
        self.measured_layout_h.set(Some(layout_h));
        // A TRACKED copy, so the build re-runs when the layout's height changes (a resize — the anchors follow
        // either way because this pass recomputes them, but rules that only run in the build, like the
        // square-corner `is_full` test, need the dependency). Set only on change, so nothing is marked dirty by a
        // pass that found the same number.
        if (self.layout_h_state.get() - layout_h).abs() > f32::EPSILON {
            self.layout_h_state.set(layout_h);
        }

        let peek = self.peek_px;
        // The first frame: the panel's offset has not been set yet, so snap the anchors to the state it is in
        // (normally `PartiallyExpanded`) BEFORE measuring — without this the first layout would place the panel
        // at y=0.
        if self.sheet_state.offset().is_nan() {
            self.sheet_state
                .update_anchors_scaffold(layout_h, peek, self.sheet_h.peek());
        }

        let out = self.inner.measure(nodes, policies, children, constraints);

        // And once the children are measured the panel's height is known, so the anchors are computed for THIS
        // pass too — the panel itself has already been placed by then, which is why the offset it uses is one
        // pass behind (the same one-pass lag the previous `on_size_changed` path had). A pass that changes none
        // of the three inputs leaves the sheet alone.
        let sheet_h = self.sheet_h.peek();
        if sheet_h > 0.0 && self.anchors_input.peek() != Some((layout_h, peek, sheet_h)) {
            self.anchors_input.set(Some((layout_h, peek, sheet_h)));
            self.sheet_state
                .update_anchors_scaffold(layout_h, peek, sheet_h);
        }

        out
    }

    fn place(
        &self,
        nodes: &mut Vec<crate::layout::node::LayoutNode>,
        children: &[usize],
        placements: &[crate::layout::node::Placement],
    ) {
        self.inner.place(nodes, children, placements);
    }
}

impl Default for BottomSheetScaffold {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
