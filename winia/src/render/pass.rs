use super::backdrop::*;
use super::helpers::*;
use super::paint::*;
use super::text_field::*;
use super::*;

// ── The render walk, with BackdropBlur handled inline ──

thread_local! {
    static CAPTURING_ITEM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Record one item subtree into its exit picture before the normal draw. The recording call is
/// guarded so the recursive render cannot capture itself again.
fn capture_item(
    nodes: &[LayoutNode],
    root_idx: usize,
    idx: usize,
    x: f32,
    y: f32,
    paint: &crate::layout::item_animation::ItemPaint,
) {
    if paint.fade_out.is_none() || CAPTURING_ITEM.with(|c| c.get()) {
        return;
    }
    let node = &nodes[idx];
    let content = node.content_box();
    if content.width <= 0.0 || content.height <= 0.0 {
        return;
    }
    let visual = paint.offset.peek();
    let captured_position = crate::unit::Offset::new(x + visual.x, y + visual.y);
    {
        let mut store = paint.exit_store.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = store.pictures.get_mut(&paint.key)
            && old.size == crate::unit::Size::new(content.width, content.height)
            && old.content_epoch == paint.content_epoch
            && old.paint_epoch == paint.paint_epoch
        {
            // The picture excludes the item paint (offset/alpha), so a moving or fading item can
            // reuse it; only its visual position needs updating.
            old.position = captured_position;
            return;
        }
    }
    CAPTURING_ITEM.with(|c| c.set(true));
    let mut recorder = skia_safe::PictureRecorder::new();
    let bounds = Rect::new(0.0, 0.0, content.width, content.height);
    {
        let canvas = recorder.begin_recording(bounds, false);
        canvas.translate((-x, -y));
        render_pass1(
            nodes,
            root_idx,
            idx,
            canvas,
            x - node.position.x,
            y - node.position.y,
            true,
            true,
        );
    }
    let picture = recorder.finish_recording_as_picture(None);
    CAPTURING_ITEM.with(|c| c.set(false));
    if let Some(picture) = picture {
        paint
            .exit_store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pictures
            .insert(
                paint.key,
                crate::layout::item_animation::CapturedItem {
                    picture,
                    position: captured_position,
                    size: crate::unit::Size::new(content.width, content.height),
                    content_epoch: paint.content_epoch,
                    paint_epoch: paint.paint_epoch,
                },
            );
    }
}

/// Whether a text paragraph is laid out at a KNOWN width, which is when Skia can align its lines.
///
/// Mirrors the `width_matters` rule in `build_plain_paragraph` (Compose's `TextDelegate`: the width
/// matters when the text wraps or when it ellipsizes). Kept next to the draw branch so the two
/// cannot drift apart: aligning inside the paragraph AND shifting the origin would double-apply the
/// offset.
fn width_matters_for(soft_wrap: bool, overflow: crate::text::TextOverflow) -> bool {
    soft_wrap || overflow.is_ellipsis()
}

/// Where an empty field's caret sits: the paragraph's origin, except that a right-aligned paragraph
/// (the RTL field) starts at the right edge — with no glyph there is nothing else to ask.
pub(crate) fn empty_caret_x(align: crate::text::TextAlign, content_x: f32, content_w: f32) -> f32 {
    if align == crate::text::TextAlign::Right {
        content_x + content_w - 1.5
    } else {
        content_x
    }
}

/// Draw the retained exit pictures after the live tree. Each store owns its own exits, so two
/// lists cannot steal each other's ghosts.
fn draw_host_exits(canvas: &Canvas, host: &crate::layout::item_animation::ItemAnimationHost) {
    let mut store = host.store().lock().unwrap_or_else(|e| e.into_inner());
    let mut finished = Vec::new();
    let mut order: Vec<(u64, u64)> = store
        .exits
        .iter()
        .map(|(key, exit)| (*key, exit.order))
        .collect();
    order.sort_by_key(|(_, order)| *order);
    for (key, _) in order {
        let Some(exit) = store.exits.get(&key) else {
            continue;
        };
        let alpha = exit.alpha.peek().clamp(0.0, 1.0);
        if alpha > 0.001 {
            canvas.save();
            canvas.translate((exit.position.x, exit.position.y));
            let mut paint = Paint::default();
            paint.set_alpha_f(alpha);
            canvas.draw_picture(&exit.picture, None, Some(&paint));
            canvas.restore();
        }
        if alpha <= 0.001 && !crate::animation::has_animation_for_state(exit.alpha.state_id()) {
            finished.push(key);
        }
    }
    for key in finished {
        store.exits.remove(&key);
    }
}

/// How far a nowrap line has to slide LEFT so its caret stays inside a `content_w` wide box.
///
/// The caret is a 1.5 px stroke, so it needs 1.5 px of room plus a little air; a caret that already
/// fits leaves the line where it is. The caller shifts the paint origin (glyphs, selection and caret
/// all follow it), which is Compose's single-line window.
pub(crate) fn horizontal_window_offset(caret_x: f32, content_w: f32) -> f32 {
    (caret_x + 1.5 - content_w).max(0.0)
}

/// The item translate/opacity scope, restored by Drop so a flight early-return cannot leak canvas
/// state into the rest of the frame.
struct ItemCanvasGuard<'a> {
    canvas: &'a Canvas,
    active: bool,
    layer: bool,
}

impl<'a> ItemCanvasGuard<'a> {
    fn new(
        canvas: &'a Canvas,
        paint: Option<&crate::layout::item_animation::ItemPaint>,
        bounds: Rect,
    ) -> Self {
        let Some(paint) = paint else {
            return Self {
                canvas,
                active: false,
                layer: false,
            };
        };
        canvas.save();
        let offset = paint.offset.peek();
        canvas.translate((offset.x, offset.y));
        let alpha = paint.alpha.peek().clamp(0.0, 1.0);
        let layer = alpha < 0.999;
        if layer {
            // Bounds are in the current local space. The CTM already has `translate(offset)`; do
            // not add the offset again or Skia's parameter-space bounds move the layer twice.
            #[cfg(feature = "fps")]
            crate::fps::note_save_layer(Some(bounds));
            canvas.save_layer_alpha_f(Some(bounds), alpha);
        }
        Self {
            canvas,
            active: true,
            layer,
        }
    }
}

impl Drop for ItemCanvasGuard<'_> {
    fn drop(&mut self) {
        if self.layer {
            self.canvas.restore();
        }
        if self.active {
            self.canvas.restore();
        }
    }
}

/// Whether this node clips descendants to its own bounds (so an off-screen clipped node can cull
/// its entire subtree in O(1) without risking overflowing children).
pub(super) fn node_clips_children(node: &LayoutNode) -> bool {
    let flags = node.modifier.paint_flags();
    if (flags & crate::modifier::PAINT_FLAG_CLIP) != 0 {
        return true;
    }
    if (flags & crate::modifier::PAINT_FLAG_GRAPHICS_LAYER) == 0 {
        return false;
    }
    node.modifier.elements().iter().any(|el| match el {
        ModifierElement::GraphicsLayer { params } => params.eval().clip,
        _ => false,
    })
}

/// Whether a `ModulateAlpha` graphics layer can skip an offscreen `save_layer` and modulate
/// every primitive's alpha directly across the subtree. Conservatively returns `false` if any
/// descendant paints text, custom draw closures, shadows, ripples, blur, focus rings, or an
/// incompatible layer.
pub(super) fn can_modulate_alpha_subtree(nodes: &[LayoutNode], idx: usize, is_root: bool) -> bool {
    let Some(node) = nodes.get(idx) else {
        return false;
    };
    if node.has_text_content || node.has_richtext_content || node.focused {
        return false;
    }
    let flags = node.modifier.paint_flags();
    const UNSUPPORTED_MASK: u32 = crate::modifier::PAINT_FLAG_DRAW
        | crate::modifier::PAINT_FLAG_CUSTOM_DRAW
        | crate::modifier::PAINT_FLAG_SHADOW
        | crate::modifier::PAINT_FLAG_INNER_SHADOW
        | crate::modifier::PAINT_FLAG_RIPPLE
        | crate::modifier::PAINT_FLAG_BACKDROP_BLUR
        | crate::modifier::PAINT_FLAG_BLUR
        | crate::modifier::PAINT_FLAG_TEXT_FIELD
        | crate::modifier::PAINT_FLAG_FOCUSABLE;
    if (flags & UNSUPPORTED_MASK) != 0 {
        return false;
    }
    if !is_root && (flags & crate::modifier::PAINT_FLAG_GRAPHICS_LAYER) != 0 {
        if let Some(gl) = node.modifier.graphics_layer_params() {
            let compatible = gl.color_filter.is_none()
                && gl.render_effect.is_none()
                && gl.shadow_elevation <= 0.0
                && gl.compositing != crate::graphics::CompositingStrategy::Offscreen
                && (gl.alpha >= 1.0
                    || gl.compositing == crate::graphics::CompositingStrategy::ModulateAlpha);
            if !compatible {
                return false;
            }
        }
    }
    node.children
        .iter()
        .all(|&child| can_modulate_alpha_subtree(nodes, child, false))
}

/// Whether this node's own draw can extend past `margin` outside its layout box.
pub(super) fn node_may_overflow_cull_margin(node: &LayoutNode, margin: f32) -> bool {
    let flags = node.modifier.paint_flags();
    if (flags & crate::modifier::PAINT_FLAG_DRAW) != 0 {
        return true;
    }
    const OVERFLOW_MASK: u32 = crate::modifier::PAINT_FLAG_GRAPHICS_LAYER
        | crate::modifier::PAINT_FLAG_SHADOW
        | crate::modifier::PAINT_FLAG_BLUR
        | crate::modifier::PAINT_FLAG_TEXT_VISIBLE;
    if (flags & OVERFLOW_MASK) == 0 {
        return false;
    }
    let clips = node_clips_children(node);
    node.modifier.elements().iter().any(|el| match el {
        ModifierElement::GraphicsLayer { params } => {
            let gl = params.eval();
            gl.translation_x != 0.0
                || gl.translation_y != 0.0
                || gl.scale_x != 1.0
                || gl.scale_y != 1.0
                || gl.rotation_x != 0.0
                || gl.rotation_y != 0.0
                || gl.rotation_z != 0.0
                || (gl.shadow_elevation * 2.0 + 4.0) > margin
        }
        ModifierElement::Shadow { params, .. } => {
            let p = params.eval();
            let spread = p.radius * 2.0 + p.spread * 2.0;
            p.offset_x.abs() + spread > margin || p.offset_y.abs() + spread > margin
        }
        ModifierElement::Blur { radius } => (radius.eval() * 3.0) > margin,
        ModifierElement::TextContent { overflow, .. } => {
            !clips && *overflow == crate::text::TextOverflow::Visible
        }
        ModifierElement::RichTextContent { overflow, .. } => {
            !clips && *overflow == crate::text::TextOverflow::Visible
        }
        _ => false,
    })
}

    #[cfg(test)]
    pub(super) static MODULATE_ALPHA_FAST_PATH_HITS: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

pub(super) fn render_pass1(
    nodes: &[LayoutNode],
    root_idx: usize,
    idx: usize,
    canvas: &Canvas,
    parent_x: f32,
    parent_y: f32,
    layer_root: bool,
    // This subtree is painted on a ROOTLESS canvas (a layer entry above it):
    // the ancestor translate is not on the canvas, so a transitioning node
    // inside must not add its frozen scroll sum. `layer_root` cannot answer
    // this — it is about the node itself, this is about the canvas.
    rootless: bool,
) {
    let node = &nodes[idx];
    // Anything that is not painted in place is skipped here: a flight end lifted into the transition
    // layer (a canvas clip can never be un-set by a descendant, so the layer paints it after the whole
    // tree — that is what lets it land above non-shared siblings), chrome that opted into the scope
    // overlay, and a PLACEHOLDER (a marked copy of a key a flight already owns: the flight paints the
    // animated rect, so a second static copy must not appear). Layout, state and hit testing are
    // untouched; only paint moves.
    if !layer_root && node.paint_disposition() != PaintDisposition::InTree {
        return;
    }
    // Compose's `Modifier.visible` (`Visible.kt:96-109`): the node keeps its measured size and its
    // place in layout, but it is not painted, and neither is anything below it.
    if !node.modifier.is_visible() {
        return;
    }
    let x = parent_x + node.position.x;
    let y = parent_y + node.position.y;
    // Content box, NOT `measured_size`: while a flight reports a placeholder
    // size (Compose `PlaceHolderSize`) the latter is what the PARENT was told,
    // so painting, clipping and child placement must use this instead.
    let content_box = node.content_box();
    let w = content_box.width;
    let h = content_box.height;
    if w <= 0.0 || h <= 0.0 {
        return;
    }

    // Item animation (Compose's `animateItem`): the item is painted where it WAS, and the offset
    // travels to 0 as the layout settles; the alpha layer covers the whole item for enter/exit fade.
    let rect = Rect::new(x, y, x + w, y + h);
    let item_paint = if CAPTURING_ITEM.with(|c| c.get()) {
        None
    } else {
        node.item_paint.clone()
    };

    // VIEWPORT CULL. A node whose box cannot reach the visible region is skipped together with its
    // whole subtree. Compose gets the same effect from Skia's clip quick-reject — but that only
    // removes the graphics work; the per-node walk (modifier reads, paint assembly, save/restore,
    // layer setup) still runs, and in winia that walk is what dominates a scrolling frame (measured
    // on this demo: 2994 painted nodes, ~6us each, 17-20 ms of an 81 ms dev frame).
    //
    // MARGIN covers what paints OUTSIDE the node's own box: elevation shadows and their blur, the
    // focus ring, and the slack the scroll clip already grants its content.
    // Item animation offsets can shift a node back into the viewport, so skip culling when active.
    const CULL_MARGIN: f32 = 128.0;
    if item_paint.is_none()
        && let Some(clip) = canvas.local_clip_bounds()
    {
        let reachable = rect.right + CULL_MARGIN > clip.left
            && rect.left - CULL_MARGIN < clip.right
            && rect.bottom + CULL_MARGIN > clip.top
            && rect.top - CULL_MARGIN < clip.bottom;
        if !reachable {
            let own_overflow = node_may_overflow_cull_margin(node, CULL_MARGIN);
            if !own_overflow {
                if node_clips_children(node) || node.children.is_empty() {
                    return;
                }
                // This node cannot paint inside the clip, but it does not clip its children.
                // Skip its own paint work while still visiting descendants so overflowing text,
                // translations, wide shadows, or custom draw nodes cannot vanish silently.
                if node.children_have_z {
                    for child in crate::layout::node::paint_order(nodes, &node.children) {
                        render_pass1(nodes, root_idx, child, canvas, x, y, false, rootless);
                    }
                } else {
                    for &child in &node.children {
                        render_pass1(nodes, root_idx, child, canvas, x, y, false, rootless);
                    }
                }
                return;
            }
        }
    }

    // Item animation (Compose's `animateItem`): run exit-picture capture after viewport culling so
    // off-screen non-animating nodes never record pictures.
    let item_host = node.modifier.item_animation_host().cloned();
    if let Some(paint) = &item_paint {
        capture_item(nodes, root_idx, idx, x, y, paint);
    }
    let _item_canvas = ItemCanvasGuard::new(canvas, item_paint.as_deref(), rect);

    // The box this node's OWN content occupies: `rect` minus whatever its
    // `Modifier::minimum_interactive_size` moved inward. Compose gets the same split by nesting —
    // `InteractiveComponentSize.kt:125-133` measures an inner `.size(40)` and reports `max(content, 48)`
    // for the outer box — while winia has one flat box.
    //
    // Used by the background, border, ripple, backdrop blur, the graphics layer (its clip AND its
    // transform) and the focus ring. NOT by everything: `draw_shadow_layer`, the elevation-shadow shape,
    // custom draw nodes, draw nodes and wrapping draw nodes still take `rect` — none of which any in-repo
    // component pairs with a minimum-interactive inset.
    //
    // It comes from the node's inset FIELD, not from the `MinimumInteractive*AlignmentLine`s: a container
    // merges its children's alignment lines (`layout/node.rs:3346-3367`), so reading the LINE would inset
    // the background of every ancestor that merely CONTAINS a Button — the expanded SearchBar panel among
    // them. Padding is deliberately NOT folded in: it has its own meaning for text and children, and
    // composing the two would move the background of every padded component (Badge, SearchBar and
    // SplitButton rely on their background filling the node).
    // A node whose own minimum-interactive modifier grew its box paints its CONTENT box, centred in
    // the box it ended up with — which is what Compose does (the modifier centres the content and
    // the content keeps its own size). Sizing the paint from the touch target instead took the
    // difference off BOTH sides, so a parent that forced the node narrower than the target (a
    // ButtonGroup squeezing an item) got a box narrower than the layout asked for, offset from the
    // slot it was placed in.
    let paint_rect = if let Some((left, top, pw, ph)) = node.minimum_interactive_painted {
        // A parent forced the node and said exactly what to paint (a squeezed ButtonGroup item).
        Rect::new(x + left, y + top, x + left + pw, y + top + ph)
    } else {
        match node.minimum_interactive_content {
            Some((content_w, content_h)) => {
                // CENTRED — that is what the modifier does with its content. A parent that wants it
                // somewhere else says so through `minimum_interactive_painted` above.
                let (left, top) = ((w - content_w) / 2.0, (h - content_h) / 2.0);
                Rect::new(x + left, y + top, x + left + content_w, y + top + content_h)
            }
            None => Rect::new(x, y, x + w, y + h),
        }
    };

    // Shared-element flight visuals (Tier 0): outermost morph — pure
    // render-phase (translate/scale/alpha/clip), zero recomposition.
    // Backdrop blur snapshots AFTER the transform (whatever lies beneath the
    // visual position); backdrop-blur heroes are a documented limitation.
    // Nested limitation: a transitioning descendant of a transitioning node
    // compounds both transforms (no ancestor-flight guard) — do not put
    // shared markers on descendants of shared markers.
    // bg/border/clip-element morphs consume `tf_radii` below (radii pairs in
    // layout space — pre-divided by the flight axis scales).
    let (tf_saved, tf_layered, tf_radii, tf_scale): (
        bool,
        bool,
        Option<[(f32, f32); 4]>,
        // The scale the flight transform applies; `RoundedCorner` needs it to turn its
        // device-space radius into the pre-divided one the canvas expects.
        Option<(f32, f32)>,
    ) = if let Some(t) = node.transition.as_ref() {
        // Unclamped progress: spring overshoot (t > 1 / t < 0) flies past
        // the endpoint — the Compose spring look. Every consumer
        // (lerp, radii, clip, hit) shares this single t; only opacity
        // stays clamped (alpha()) and degenerate rects stay invisible.
        // Paint follows the SAME arc-aware lerped() as hit (a raw
        // start.lerp here would silently straighten arc flights).
        let l = t.lerped();
        let alpha = t.alpha();
        if alpha <= 0.001 || l.width <= 0.0 || l.height <= 0.0 {
            return;
        }
        // Render-time trace (node level): the flight's painted rect, radii, clip and alpha are all
        // produced HERE and stored nowhere — the layout tree only knows the end's own layout box, and the
        // flight records describe the flight's decision rather than the geometry this call was handed.
        // Recorded before the early-return above would have skipped it, i.e. only what is really painted.
        if crate::debug::animation::enabled() {
            let mut r = crate::debug::animation::TraceRecord::render(node.slot_key);
            r.role = Some(match t.role {
                TransitionRole::Source => "Source",
                TransitionRole::Target => "Target",
                TransitionRole::Morph => "Morph",
            });
            r.flight = Some(t.flight);
            r.progress = Some(t.progress);
            r.painted = Some(crate::debug::animation::TraceRect {
                x: l.x,
                y: l.y,
                w: l.width,
                h: l.height,
            });
            r.alpha = Some(alpha);
            r.radii = Some(t.radii());
            r.clip = Some(t.clip);
            r.detail = Some(format!("node={:#x}", node.id));
            crate::debug::animation::record(r);
        }
        canvas.save();
        // Expand wipes in from the edge — force the lerped-bounds clip
        // even when the marker asked for none (else content overflows).
        // Morphs never run channels (same content, no appear/disappear).
        let fx_clip = match (&t.role, t.bounds_fx.as_ref()) {
            (TransitionRole::Morph, _) | (_, None) => false,
            (TransitionRole::Target, Some((enter, _))) => enter.expand || enter.expand_h,
            (TransitionRole::Source, Some((_, exit))) => exit.expand || exit.expand_h,
        };
        if t.clip || fx_clip {
            canvas.clip_rrect(t.canvas_rrect(), None, Some(true));
        }
        // Ancestor scroll add-back (BLOCKER #1): the canvas carries
        // translate(-S) from scrolled ancestors while `l` is
        // scroll-corrected — painting at `l + S` lands exactly on the
        // lerped rect (the frame hit test and ghost routing use).
        // Pivot stays the pure layout origin: content is drawn at layout
        // coords, so final(p) = l + S - S + s*(p - node_origin).
        // A LAYER ROOT renders on a canvas with no ancestor translate and
        // at a scroll-corrected origin, so it must not add the sum back —
        // the same bit that routed this node to the layer (skip in the
        // walk, paint here) decides the add-back too, so the two can never
        // disagree.
        // The canvas decides, not the node: a layer entry is painted with no
        // ancestor translate, so neither it nor anything below it may add
        // the frozen scroll sum back (that would double-count).
        let scroll = if rootless { (0.0, 0.0) } else { t.scroll };
        canvas.translate((l.x + scroll.0, l.y + scroll.1));
        // sharedBounds enter/exit channels, evaluated at appearance
        // amount q (target appears with p, source disappears with 1-p).
        // Slide offsets, scale k and expand (≈ scale-about-edge; layout
        // followers already sit at end state under JumpCut, so expand
        // reads as scale+clip). Element flights and morphs skip.
        // ORDER: channels live in DEVICE space (right after the flight
        // translate, before the flight scale) — appending them after
        // scale would multiply offsets by the axis scales (which differ
        // per end: the ghost grows while the target shrinks).
        if let Some((enter, exit)) = t.bounds_fx.as_ref() {
            let (cfg, q) = match t.role {
                TransitionRole::Target => (enter, t.progress),
                TransitionRole::Source => (exit, 1.0 - t.progress),
                TransitionRole::Morph => (enter, 1.0),
            };
            if !matches!(t.role, TransitionRole::Morph) {
                if let Some((dir, off)) = cfg.slide {
                    let full = match dir {
                        SlideDirection::Left | SlideDirection::Right => l.width,
                        SlideDirection::Up | SlideDirection::Down => l.height,
                    };
                    let dist = match off {
                        SlideOffset::Fixed(px) => px,
                        SlideOffset::Fraction(f) => f * full,
                    };
                    let o = (1.0 - q) * dist;
                    let (ox, oy) = match dir {
                        SlideDirection::Left => (-o, 0.0),
                        SlideDirection::Right => (o, 0.0),
                        SlideDirection::Up => (0.0, -o),
                        SlideDirection::Down => (0.0, o),
                    };
                    canvas.translate((ox, oy));
                }
                // Scale pivot is RELATIVE to the lerped origin (this block
                // sits before the flight scale — absolute device pivots
                // would be scaled along; same trap as the slide above).
                // NOTE: expand takes over the scale pivot (single merged
                // k) — combining scale+expand on one endpoint is
                // discouraged (Compose layers them; v1 merges).
                let mut kx = 1.0f32;
                let mut ky = 1.0f32;
                let mut px = l.width * cfg.transform_origin.0;
                let mut py = l.height * cfg.transform_origin.1;
                if cfg.scale {
                    let k = cfg.scale_from + (1.0 - cfg.scale_from) * q;
                    kx *= k;
                    ky *= k;
                }
                if cfg.expand {
                    ky *= q;
                    px = l.width * 0.5;
                    py = match cfg.expand_from {
                        ExpandFrom::Top => 0.0,
                        ExpandFrom::Bottom => l.height,
                    };
                }
                if cfg.expand_h {
                    kx *= q;
                    px = match cfg.expand_from_h {
                        ExpandFromH::Start => 0.0,
                        ExpandFromH::End => l.width,
                    };
                    py = l.height * 0.5;
                }
                if (kx - 1.0).abs() > 1e-6 || (ky - 1.0).abs() > 1e-6 {
                    canvas.translate((px, py));
                    canvas.scale((kx, ky));
                    canvas.translate((-px, -py));
                }
            }
        }
        // Scale the content box into the lerped rect. `paint_scale` owns the
        // rule (and is unit-tested): a RE-MEASURED end must not scale at all
        // — its content was already laid out at the animated size, and the
        // box trails `lerped()` by one poll (writers run after layout), so
        // scaling by `l/box` would stretch the freshly re-flowed content by
        // the frame delta (measured 1.22-1.29x in the real app loop).
        // Everything else scales its content box into the lerped rect.
        let (sx, sy) = t.paint_scale(w, h);
        canvas.scale((sx, sy));
        // Scale about the lerped origin (not the canvas origin): content
        // drawn at layout coords must land on the lerped rect, i.e.
        // final(p) = l + s*(p - node_origin). Same pivot convention as
        // apply_gl_transform and remap_hit. The offset places the content by
        // Compose `Alignment` when the fit does not fill both axes (it is already
        // in node coords, i.e. divided by the scale, because it is applied inside
        // `canvas.scale`).
        let (off_x, off_y) = t.paint_offset(w, h);
        canvas.translate((-x + off_x, -y + off_y));
        let mut layered = false;
        if alpha < 0.999 {
            let mut paint = skia_safe::Paint::default();
            paint.set_alpha_f(alpha);
            let clip_none = matches!(
                crate::transition::overlay_clip_of(&node.modifier),
                crate::transition::OverlayClip::None
            );
            let layer_bounds = if clip_none {
                None
            } else {
                Some(Rect::from_xywh(x, y, w, h))
            };
            #[cfg(feature = "fps")]
            crate::fps::note_save_layer(layer_bounds);
            let rec = match layer_bounds.as_ref() {
                Some(bounds) => skia_safe::canvas::SaveLayerRec::default()
                    .bounds(bounds)
                    .paint(&paint),
                None => skia_safe::canvas::SaveLayerRec::default().paint(&paint),
            };
            canvas.save_layer(&rec);
            layered = true;
        }
        (
            true,
            layered,
            Some(t.radii_pairs(
                if t.remeasure { l.width } else { w },
                if t.remeasure { l.height } else { h },
            )),
            Some((sx, sy)),
        )
    } else {
        (false, false, None, None)
    };
    // Layout-space morph rect for the Clip-element arm (lands exactly on the
    // lerped bounds under the flight transform, by linearity) — shaped by Compose's
    // `overlayClip` read from THIS node's marker (per-end, like Compose): the flight's own
    // corner quad by default, square corners for `Rectangle`, a device-space radius for
    // `RoundedCorner` (resolved on the lerped rect), and no clip at all for `None`.
    let tf_clip_rr: Option<skia_safe::RRect> = match (tf_radii, tf_scale) {
        (Some(r), Some((sx, sy))) => {
            match crate::transition::overlay_clip_of(&node.modifier) {
                crate::transition::OverlayClip::None => None,
                crate::transition::OverlayClip::Rectangle => Some(skia_safe::RRect::new_rect(rect)),
                crate::transition::OverlayClip::RoundedCorner(radius) => {
                    // The radius is device-space, so pre-divide by the paint scale — the
                    // same convention `radii_pairs` uses (the clip is drawn inside
                    // `canvas.scale`).
                    let rx = radius / sx.abs().max(1e-6);
                    let ry = radius / sy.abs().max(1e-6);
                    Some(skia_safe::RRect::new_rect_xy(rect, rx, ry))
                }
                crate::transition::OverlayClip::Bounds => Some(skia_safe::RRect::new_rect_radii(
                    rect,
                    &crate::transition::rrect_vectors(r),
                )),
            }
        }
        _ => None,
    };

    // Background blur runs BEFORE any of the node's own content (background, text, children) is
    // drawn, so the snapshot holds only what lies beneath it — ancestors and earlier siblings —
    // which is Compose's backdropBlur semantics. The v1 recipe: snapshot in physical pixels, blur a
    // crop rect, clip to the node, then draw back snapped to the pixel grid (draw_image does not
    // resample).
    let node_paint_flags = node.modifier.paint_flags();
    if (node_paint_flags & crate::modifier::PAINT_FLAG_BACKDROP_BLUR) != 0
        && let Some(radius) = node.modifier.backdrop_blur_radius()
    {
        // The blurred region is the container, not the node: the node may have been grown to the 48 dp
        // touch target, and blurring that samples outside the control that owns it.
        draw_backdrop_blur(
            canvas,
            paint_rect.x(),
            paint_rect.y(),
            paint_rect.width(),
            paint_rect.height(),
            radius,
        );
    }

    // The graphic layer wraps the whole node (background, text, children) and applies alpha, a
    // transform and a colour filter.
    let gl_params = if (node_paint_flags & crate::modifier::PAINT_FLAG_GRAPHICS_LAYER) != 0 {
        node.modifier.graphics_layer_params()
    } else {
        None
    };
    // Render-time trace (node level): the alpha a `graphics_layer` contributed exists only here — it is read
    // from the modifier chain at paint time and never stored. A `Modifier::alpha` or an animated layer alpha
    // (a fade) was therefore invisible to every other channel.
    if crate::debug::animation::enabled()
        && let Some(gl) = gl_params.as_ref()
        && (gl.alpha < 1.0
            || gl.scale_x != 1.0
            || gl.scale_y != 1.0
            || gl.translation_x != 0.0
            || gl.translation_y != 0.0
            || gl.rotation_z != 0.0)
    {
        let mut r = crate::debug::animation::TraceRecord::render(node.slot_key);
        r.phase = Some("graphics_layer");
        r.alpha = Some(gl.alpha);
        r.layout = Some(crate::debug::animation::TraceRect { x, y, w, h });
        r.detail = Some(format!(
            "scale=({:.4},{:.4}) translate=({:.2},{:.2}) rot_z={:.2} clip={}",
            gl.scale_x, gl.scale_y, gl.translation_x, gl.translation_y, gl.rotation_z, gl.clip
        ));
        crate::debug::animation::record(r);
    }
    let mut modulate_guard = ModulateAlphaGuard::inactive();
    let gl_saved = if let Some(gl) = gl_params
        && !graphics_layer_is_identity(&gl)
    {
        // A zero-scale layer without a layer shadow renders no pixels (matches zero-alpha skip
        // above). Skip the entire subtree before applying transforms or falling back to save_layer
        // on child SVGs (e.g. collapsed Checkbox check/dash glyphs).
        if gl.shadow_elevation <= 0.0
            && (gl.scale_x.abs() <= 1e-4 || gl.scale_y.abs() <= 1e-4)
        {
            if tf_layered {
                canvas.restore();
            }
            if tf_saved {
                canvas.restore();
            }
            return;
        }
        let has_alpha = gl.alpha < 1.0;
        let use_modulate_alpha = has_alpha
            && gl.compositing == crate::graphics::CompositingStrategy::ModulateAlpha
            && gl.color_filter.is_none()
            && gl.render_effect.is_none()
            && gl.shadow_elevation <= 0.0
            && can_modulate_alpha_subtree(nodes, idx, true);
        if use_modulate_alpha {
            #[cfg(test)]
            MODULATE_ALPHA_FAST_PATH_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            modulate_guard = ModulateAlphaGuard::push(gl.alpha);
            canvas.save();
        } else if graphics_layer_needs_layer(&gl) {
            let mut paint = skia_safe::Paint::default();
            if let Some(cf) = &gl.color_filter
                && let Some(filter) = to_skia_color_filter(cf)
            {
                paint.set_color_filter(filter);
            }
            if has_alpha {
                paint.set_alpha_f(gl.alpha.clamp(0.0, 1.0));
            }
            let mut layer_bounds = paint_rect;
            if let Some(crate::graphics::RenderEffect::Blur { radius }) = &gl.render_effect
                && *radius > 0.0
                && let Some(filter) = skia_safe::image_filters::blur(
                    (*radius, *radius),
                    skia_safe::TileMode::Clamp,
                    None,
                    None,
                )
            {
                paint.set_image_filter(filter);
                let pad = (*radius * 3.0).ceil();
                layer_bounds = layer_bounds.with_outset((pad, pad));
            }
            if gl.shadow_elevation > 0.0 {
                let pad = (gl.shadow_elevation * 2.0 + 4.0).ceil();
                layer_bounds = layer_bounds.with_outset((pad, pad));
            }
            let may_overflow_unclipped = !gl.clip
                && (node
                    .modifier
                    .elements()
                    .iter()
                    .any(|el| matches!(el, ModifierElement::Shadow { .. }))
                    || (node_paint_flags & crate::modifier::PAINT_FLAG_DRAW) != 0);
            let layer_bounds = if may_overflow_unclipped
                || gl.translation_x != 0.0
                || gl.translation_y != 0.0
                || gl.scale_x != 1.0
                || gl.scale_y != 1.0
                || gl.rotation_x != 0.0
                || gl.rotation_y != 0.0
                || gl.rotation_z != 0.0
            {
                None
            } else {
                if !gl.clip && node.focused {
                    layer_bounds = layer_bounds.with_outset((8.0, 8.0));
                }
                Some(layer_bounds)
            };
            let rec = match layer_bounds.as_ref() {
                Some(bounds) => skia_safe::canvas::SaveLayerRec::default()
                    .bounds(bounds)
                    .paint(&paint),
                None => skia_safe::canvas::SaveLayerRec::default().paint(&paint),
            };
            #[cfg(feature = "fps")]
            crate::fps::note_save_layer(layer_bounds);
            canvas.save_layer(&rec);
        } else {
            canvas.save();
        }
        // graphicsLayer shadowElevation: transform, draw, restore, so the shadow follows a 3D
        // distortion and takes no part in clipping the content (Compose puts a layer shadow outside
        // the bounds).
        if gl.shadow_elevation > 0.0 {
            canvas.save();
            // Transform around the container's centre, for the same reason.
            apply_gl_transform(
                canvas,
                &gl,
                paint_rect.x(),
                paint_rect.y(),
                paint_rect.width(),
                paint_rect.height(),
            );
            let shape = gl.shadow_shape.unwrap_or(crate::graphics::Shape::Rectangle);
            draw_elevation_shadow(
                canvas,
                rect,
                &shape,
                gl.shadow_elevation,
                gl.ambient_shadow_color,
                gl.spot_shadow_color,
            );
            canvas.restore();
        }
        // Clip to the layer's bounds, BEFORE the transform (Compose semantics: clip to the layer bounds
        // first and transform second, so a rotation cuts the corners off — clipping after the transform
        // would rotate with the content and cancel itself out). `paint_rect`: the layer's bounds are the
        // container, not the 48 dp touch target the node was grown to.
        if gl.clip {
            canvas.clip_rect(paint_rect, None, true);
        }
        // `paint_rect` too: the layer's bounds are the container, not the 48 dp touch target the node was
        // grown to — the same box the shadow transform above rotates around.
        apply_gl_transform(
            canvas,
            &gl,
            paint_rect.x(),
            paint_rect.y(),
            paint_rect.width(),
            paint_rect.height(),
        );
        true
    } else {
        false
    };
    let mut blur_radius: Option<f32> = None;
    let mut clip_shape: Option<crate::graphics::Shape> = None;
    // A shadow (elevation, shape, colour) paints on the same layer as a background in chain order.
    // With clip=true it joins `clip_shape`, which clips the CONTENT — never the shadow, matching
    // Compose. The shadow layer is drawn straight from the pre-scan; see the note below.
    let mut text: Option<(
        &str,
        f32,
        &crate::graphics::Color,
        usize,
        crate::text::TextAlign,
        crate::text::TextOverflow,
        crate::text::FontWeight,
        crate::text::FontSlant,
        bool,
        f32,
        Option<f32>,
    )> = None;
    let mut scroll_offset_v: Option<f32> = None;
    let mut scroll_offset_h: Option<f32> = None;

    // The leaf's padding offset: measure has already added it back to the size, so the CONTENT is
    // inset by it (with `start` on the right under RTL). Uses the value RESOLVED during measure
    // (element padding + window insets, with a dynamic dimension evaluated once): re-deriving it
    // from the modifier would miss the insets and give `resolved_padding` a second source.
    let (pad_s, pad_t, pad_e, pad_b) = node.resolved_padding;
    let pad_rtl = node.layout_direction == crate::layout::LayoutDirection::Rtl;
    let (content_x, content_y, content_w, content_h) = match node.content_box_override {
        // `paddingFrom` measured the content's own box against its alignment line — how much padding
        // the line needs is only known after the content is measured, so the node carries the result
        // instead of the modifier being asked again. A container moves its children and leaves this
        // `None`, falling through to the padding arithmetic below.
        Some((inset_x, inset_y, w_inner, h_inner)) => (x + inset_x, y + inset_y, w_inner, h_inner),
        None => (
            x + if pad_rtl { pad_e } else { pad_s },
            y + pad_t,
            (w - pad_s - pad_e).max(0.0),
            (h - pad_t - pad_b).max(0.0),
        ),
    };

    // `paint_rect` (computed beside `rect` above) is the box the backgrounds and borders use.

    // The shadow must go UNDERNEATH: before the main loop paints any background, whatever the chain
    // order says, because Compose's shadow is its own graphicsLayer beneath the content. The
    // pre-scan used to run after the main loop, which painted the shadow over the background and
    // darkened the card (a green card measured at about 0.6 of its colour).
    if (node.modifier.paint_flags() & crate::modifier::PAINT_FLAG_SHADOW) != 0 {
        #[cfg(feature = "fps")]
        crate::fps::note_modifier_scan();
        for el in node.modifier.elements() {
            if let ModifierElement::Shadow { params, shape, .. } = el {
                let shape = shape.eval();
                let params = params.eval();
                draw_shadow_layer(canvas, rect, &shape, &params);
            }
        }
    }

    // The background painted last in this node's chain (colour and shape). When a border's colour
    // and shape both match it, the stroke is skipped and the two merge into one fill, so a
    // translucent colour is not blended twice.
    let mut last_background: Option<(crate::graphics::Color, crate::graphics::Shape)> = None;
    let mut last_ripple_shape_idx: Option<usize> = None;
    let mut last_focus_shape_idx: Option<usize> = None;
    if (node_paint_flags & crate::modifier::PAINT_FLAG_MAIN_PASS) != 0 {
        #[cfg(feature = "fps")]
        crate::fps::note_modifier_scan();
        for (el_idx, el) in node.modifier.elements().iter().enumerate() {
            match el {
                ModifierElement::Background { .. }
                | ModifierElement::BackgroundBrush { .. }
                | ModifierElement::Border { .. } => {
                    last_ripple_shape_idx = Some(el_idx);
                    last_focus_shape_idx = Some(el_idx);
                }
                ModifierElement::Clip { .. } => {
                    last_focus_shape_idx = Some(el_idx);
                }
                _ => {}
            }
            match el {
                ModifierElement::Blur { radius } => {
                blur_radius = Some(radius.eval());
            }
            ModifierElement::Clip { shape } => {
                clip_shape = Some(shape.eval());
            }
            ModifierElement::Shadow { shape, clip, .. } => {
                if *clip {
                    clip_shape = Some(shape.eval());
                }
            }
            ModifierElement::VerticalScroll { state, .. } => {
                let mut off = state.offset.get();
                // reverseLayout (a reversed LazyColumn) mirrors the scroll translation:
                // scroll_origin = content - vh - offset, so content coordinates run bottom-up.
                if node.scroll_reverse {
                    off = (node.scroll_content_height - node.scroll_viewport_height - off).max(0.0);
                }
                scroll_offset_v = Some(off);
            }
            ModifierElement::HorizontalScroll { state, .. } => {
                let mut off = state.offset.get();
                if node.scroll_reverse {
                    off = (node.scroll_content_width - node.scroll_viewport_width - off).max(0.0);
                }
                scroll_offset_h = Some(off);
            }
            // The text-field container (M3 Filled/Outlined: background, indicator, outline, label,
            // supporting text).
            ModifierElement::TextFieldVisual {
                variant,
                shape,
                colors: _,
                container_color,
                enabled: _,
                read_only: _,
                cursor_color: _,
                indicator_color,
                focus_progress,
                offset_mapping: _,
                supporting,
            } => {
                // The container rect: supporting text is carved out of it (supporting text draws
                // 4 dp below the container, so the node's height is container + 4 + 16).
                let supporting_h = supporting.as_ref().map_or_else(
                    || {
                        // Composable supporting content: carved out by measured height + 4.
                        node.children
                            .iter()
                            .find_map(|&ci| {
                        let cn = &nodes[ci];
                                let is_supporting = cn.modifier.elements().iter().any(|el| {
                                    matches!(el, ModifierElement::TextFieldSlot { role }
                                        if *role == crate::text::field::TextFieldSlotRole::Supporting)
                                });
                                is_supporting.then_some(4.0 + cn.measured_size.height)
                            })
                            .unwrap_or(0.0)
                    },
                    |sv| sv.height(),
                );
                let container_rect = Rect::new(x, y, x + w, y + h - supporting_h);
                // The label, placeholder, icons and prefix/suffix are all CHILDREN (the container
                // is laid out by the text field's own policy). For an Outlined field the label gap
                // comes from where the Label child was placed: a floated label rises past the
                // container's top, and the gap spans the label's horizontal range plus 4 dp of M3's
                // populated-label padding.
                let cutout = if *variant == crate::text::field::TextFieldVariant::Outlined {
                    node.children.iter().find_map(|&ci| {
                        let cn = &nodes[ci];
                        let is_label = cn.modifier.elements().iter().any(|el| {
                            matches!(el, ModifierElement::TextFieldSlot { role }
                                if *role == crate::text::field::TextFieldSlotRole::Label)
                        });
                        if !is_label {
                            return None;
                        }
                        // A child's position is relative to the CONTAINER, which is this node, so the
                        // gap is built from this node's absolute x/y. Using the parent's coordinates
                        // puts the gap in the wrong place.
                        let (lx, ly) = (x + cn.position.x, y + cn.position.y);
                        if ly >= container_rect.top {
                            return None;
                        } // Expanded state: no gap
                        Some(Rect::new(
                            lx - 4.0,
                            ly,
                            lx + cn.measured_size.width + 4.0,
                            ly + cn.measured_size.height,
                        ))
                    })
                } else {
                    None
                };
                let focus_p = focus_progress.peek();
                let shape = shape.eval();
                draw_text_field_container(
                    canvas,
                    container_rect,
                    variant,
                    &shape,
                    &container_color,
                    &indicator_color.peek(),
                    focus_p,
                    cutout,
                );
                // Supporting text, 4 dp below the container.
                if let Some(sv) = supporting {
                    draw_text_field_aux_text(
                        canvas,
                        sv.content.as_str(),
                        sv.font_size,
                        sv.font_weight,
                        sv.font_style,
                        sv.letter_spacing,
                        sv.line_height,
                        &sv.color,
                        (x + 16.0, container_rect.bottom + 4.0),
                        w - 32.0,
                        node.layout_direction,
                    );
                }
            }
            // A custom draw (a Slider's track or thumb), called with the node's rect.
            ModifierElement::CustomDraw { f } => {
                f(canvas, rect);
            }
            // An icon draws inside the content box, inset by the leaf's padding.
            ModifierElement::DrawIcon { spec } => {
                draw_icon(
                    canvas,
                    Rect::new(
                        content_x,
                        content_y,
                        content_x + content_w,
                        content_y + content_h,
                    ),
                    node.layout_direction,
                    spec,
                );
            }
            // A picture (`Image`): ContentScale, alignment, alpha, colour filter and filter quality.
            ModifierElement::ImageContent {
                source,
                content_scale,
                alignment,
                alpha,
                color_filter,
                filter_quality,
            } => {
                let alpha = alpha.eval();
                let color_filter = color_filter.as_ref().map(|filter| filter.eval());
                draw_image_content(
                    canvas,
                    Rect::new(
                        content_x,
                        content_y,
                        content_x + content_w,
                        content_y + content_h,
                    ),
                    source,
                    *content_scale,
                    *alignment,
                    alpha,
                    color_filter.as_ref(),
                    *filter_quality,
                    node.layout_direction,
                );
            }
            el => {
                if let Some(tp) = render_modifier_element(
                    canvas,
                    el,
                    // `paint_rect`, not the node rect: it is inset by whatever
                    // `minimum_interactive_size` added to reach the 48 dp touch target.
                    paint_rect,
                    &mut last_background,
                    tf_radii,
                ) {
                    text = Some((
                        tp.content,
                        tp.font_size,
                        tp.color,
                        tp.max_lines,
                        tp.align,
                        tp.overflow,
                        tp.font_weight,
                        tp.font_style,
                        tp.soft_wrap,
                        tp.letter_spacing,
                        tp.line_height,
                    ));
                }
            }
        }
    }
    }

    // Open draw nodes (exp/modifier-node): node chain runs after the enum chain
    // (P1-1 fix — nodes used to run before enums and were covered by them).
    // NOTE: chain order is not preserved — nodes paint uniformly after all enum
    // draws (incl. icon/image), before text. Background-layer approximation.
    if (node_paint_flags & crate::modifier::PAINT_FLAG_DRAW) != 0 {
        for draw_node in node.modifier.draw_nodes() {
            draw_node.draw(canvas, rect);
        }
        // Wrapping draw nodes, before half (exp/draw-wrap-node): same background-layer
        // slot as DrawNode. The after half runs after children + ripple (see below).
        for wrap_node in node.modifier.draw_wrap_nodes() {
            wrap_node.draw_before(canvas, rect, &node.modifier);
        }
    }

    // A content blur is a saveLayer.
    if let Some(r) = blur_radius {
        let mut paint = Paint::default();
        paint.set_image_filter(image_filters::blur(
            (r, r),
            skia_safe::TileMode::Clamp,
            None,
            None,
        ));
        let pad = (r * 3.0).ceil();
        let bounds = paint_rect.with_outset((pad, pad));
        let rec = skia_safe::canvas::SaveLayerRec::default()
            .bounds(&bounds)
            .paint(&paint);
        #[cfg(feature = "fps")]
        crate::fps::note_save_layer(Some(bounds));
        canvas.save_layer(&rec);
    }

    // A clip is set before the content draws. A transition morph takes precedence: a layout-space
    // rounded rect lands exactly on the interpolated rect under the transform, which is equivalent
    // to the screen-space clip of a transition block as long as the transform is linear; picking
    // only one of the two keeps the behaviour identical.
    let mut clipped = false;
    if let Some(rr) = tf_clip_rr {
        canvas.save();
        canvas.clip_rrect(rr, None, Some(false));
        clipped = true;
    } else if let Some(ref shape) = clip_shape {
        canvas.save();
        // Clipped at `paint_rect`, like the background, the border, the ripple, the focus ring and the
        // graphics layer: what the clip belongs to is the container a component declares inside its
        // touch target, not the target itself. Compose gets there by nesting
        // (`InteractiveComponentSize.kt:125-133` wraps an inner `.size(40)`), so a clip inside that
        // inner node is the 40 dp box; here the target IS the node, so `rect` clipped the 48 dp box
        // and a squeezed item — whose container the row steers inside it — was clipped loosely.
        match shape {
            crate::graphics::Shape::Rectangle => {
                canvas.clip_rect(paint_rect, None, Some(false));
            }
            crate::graphics::Shape::RoundedRect { corner_radius } => {
                canvas.clip_rrect(
                    RRect::new_rect_xy(paint_rect, *corner_radius, *corner_radius),
                    None,
                    Some(false),
                );
            }
            crate::graphics::Shape::PillToRounded { corner_radius, t } => {
                let percent = paint_rect.width().min(paint_rect.height()) / 2.0;
                let r = percent + (*corner_radius - percent) * *t;
                canvas.clip_rrect(RRect::new_rect_xy(paint_rect, r, r), None, Some(false));
            }
            crate::graphics::Shape::TopRoundedRect { radius } => {
                let rr = RRect::new_rect_radii(
                    paint_rect,
                    &[
                        skia_safe::Vector::new(*radius, *radius),
                        skia_safe::Vector::new(*radius, *radius),
                        skia_safe::Vector::new(0.0, 0.0),
                        skia_safe::Vector::new(0.0, 0.0),
                    ],
                );
                canvas.clip_rrect(rr, None, Some(false));
            }
            crate::graphics::Shape::RightRoundedRect { radius } => {
                canvas.clip_rrect(rrect_right_rounded(paint_rect, *radius), None, Some(false));
            }
            crate::graphics::Shape::LeftRoundedRect { radius } => {
                canvas.clip_rrect(rrect_left_rounded(paint_rect, *radius), None, Some(false));
            }
            crate::graphics::Shape::Corners {
                top_left,
                top_right,
                bottom_right,
                bottom_left,
            } => {
                canvas.clip_rrect(
                    rrect_corners(
                        paint_rect,
                        *top_left,
                        *top_right,
                        *bottom_right,
                        *bottom_left,
                    ),
                    None,
                    Some(false),
                );
            }
            crate::graphics::Shape::Pill => {
                let r = paint_rect.width().min(paint_rect.height()) / 2.0;
                canvas.clip_rrect(RRect::new_rect_xy(paint_rect, r, r), None, Some(false));
            }
            crate::graphics::Shape::Circle => {
                // Circle == Pill (see the fill path): percent-50 corners against
                // the box, not an ellipse.
                let r = paint_rect.width().min(paint_rect.height()) / 2.0;
                canvas.clip_rrect(RRect::new_rect_xy(paint_rect, r, r), None, Some(false));
            }
        }
        clipped = true;
    }

    if let Some((
        content,
        font_size,
        color,
        max_lines,
        align,
        overflow,
        font_weight,
        font_style,
        soft_wrap,
        letter_spacing,
        line_height,
    )) = text
    {
        // Compose's `textGeometricTransform` widens the DRAWN run, not the laid-out one: everything
        // below divides or multiplies by `scale_x` so the two spaces stay in step.
        let transform = crate::layout::node::text_transform(node);
        let scale_x = transform.map(|t| t.scale_x).unwrap_or(1.0);
        // Prefer the paragraph the measure pass cached, so nothing is rebuilt.
        if let Some(para) = node.cached_paragraph.borrow_mut().as_deref_mut() {
            // Only re-lay it out when the text WRAPS. A `soft_wrap(false)` paragraph was built at
            // its intrinsic width (`build_plain_paragraph`), and laying it out again at the node's
            // content width truncates it — which is what cut a button-group label to `Sta` while a
            // press narrowed its item, and exactly what `TextOverflow::Visible` exists to prevent.
            // The paragraph lives in its own space: a horizontal transform was already divided out
            // when it was built (`build_text_paragraph_at`), so re-laying it at the raw content width
            // undid that and shifted every centred scaled run right (measured: 224 for a centre at 150).
            if soft_wrap {
                para.layout(content_w / scale_x.max(0.0001));
            }
            // Compose's `LineHeightStyle`: where the text sits inside a taller line box. The box was
            // trimmed at measure time, so the paint origin moves by the same amount (`paint_dy`
            // already includes the trim), and the caret, selection and hit test follow it below.
            let line_geo = crate::layout::node::line_geometry(node, para);
            let text_y = content_y + line_geo.paint_dy;
            // Compose's `TextOverflow`: the node clips its own drawing whenever the layout
            // overflows, and `Visible` is the one value that asks for no clipping at all
            // (`TextStringSimpleNode.kt:443-448` — `willClip = layoutCache.didOverflow`).
            // winia used to build the paragraph with the ellipsis (or at an infinite width) and
            // then paint it unclipped, so `Clip` and `Visible` were indistinguishable: measured in
            // a 40 dp box with 16 sp nowrap text, both painted ink out to x=176 while only
            // `Ellipsis` stopped at 25.
            //
            // The clip is the CONTENT box, not `paint_rect`: padding belongs to the node's
            // outside in Compose (a `Modifier.padding` wraps the text node), so text never spills
            // into its own padding.
            let clips_overflow = overflow != crate::text::TextOverflow::Visible;
            let overflows = para.did_exceed_max_lines()
                || para.longest_line() * scale_x > content_w + 0.5
                || para.height() > content_h + 0.5;
            let text_clipped = clips_overflow && overflows;
            if text_clipped {
                canvas.save();
                canvas.clip_rect(
                    Rect::new(
                        content_x,
                        content_y,
                        content_x + content_w,
                        content_y + content_h,
                    ),
                    None,
                    Some(false),
                );
            }
            // Slack is how far the drawn paragraph can move inside its box. A WRAPPED paragraph
            // is clamped to the box, so a negative slack would push it out of it. An unwrapped one
            // was laid out at its intrinsic width and can be WIDER than the box — then centring or
            // right-aligning has to shift it the other way rather than pin it to the left edge,
            // which is what keeps a button-group label centred while a press narrows its item.
            // What the paragraph DRAWS across. A wrapped paragraph draws up to its intrinsic width; an
            // unwrapped CLIP/Visible one was laid out at an infinite width, so its intrinsic width IS
            // the line; an unwrapped ELLIPSIS one was laid out at the BOX width (see
            // `build_plain_paragraph`) and its line cannot be wider than that box. Using the
            // pre-ellipsis intrinsic width there computed a NEGATIVE slack (measured: a centred nowrap
            // ellipsis in a 300 dp box spilled 14 sampled pixels to the LEFT of its own box).
            let drawn_width = if soft_wrap {
                para.max_intrinsic_width()
            } else {
                para.max_width().min(para.max_intrinsic_width())
            } * scale_x;
            // The paragraph aligned itself when it knew the box (see `build_plain_paragraph`);
            // shifting the origin as well would double-apply. Only a paragraph laid out at an
            // infinite width — nowrap and not ellipsizing — needs the shift.
            let aligns_in_paragraph = width_matters_for(soft_wrap, overflow);
            let slack = if aligns_in_paragraph {
                0.0
            } else {
                content_w - drawn_width
            };
            // A NOWRAP leaf that carries a caret (a single-line text field) scrolls horizontally so
            // the caret stays inside its box: Compose's `singleLine` is a nowrap line in a moving
            // window, so typing past the edge keeps the caret visible instead of losing it off-box.
            // Everything below paints from `x_off`, so shifting it moves the glyphs, the selection
            // rectangles and the caret together.
            let horizontal_window = if !soft_wrap {
                match node.modifier.text_field_scroll_state() {
                    // Hoisted state: the stored offset is authoritative, reconciled so
                    // the caret stays in the window; limits write back for observers.
                    Some(state) => {
                        let max_off = (drawn_width - content_w).max(0.0);
                        state.write_back_limits(max_off, content_w);
                        let caret_x = if node.display_focused.get() {
                            let caret =
                                crate::text::field::offset_mapping_for_node(nodes, root_idx, idx)
                                    .map(|m| m.original_to_transformed(node.cursor_index.get()))
                                    .unwrap_or_else(|| node.cursor_index.get());
                            crate::text::TextLayout::new(para)
                                .get_cursor_position(caret)
                                .map(|(cx, _, _)| cx)
                        } else {
                            None
                        };
                        let reconciled = state.reconcile_offset(caret_x, content_w, max_off);
                        // Write the reconciled offset back so observers (and hit-testing)
                        // read the same window; epsilon-guarded so a stable frame does not
                        // schedule another recompose.
                        if (reconciled - state.offset.peek()).abs() > 0.001 {
                            state.offset.set(reconciled);
                        }
                        reconciled
                    }
                    None if node.display_focused.get() => {
                        let caret =
                            crate::text::field::offset_mapping_for_node(nodes, root_idx, idx)
                                .map(|m| m.original_to_transformed(node.cursor_index.get()))
                                .unwrap_or_else(|| node.cursor_index.get());
                        crate::text::TextLayout::new(para)
                            .get_cursor_position(caret)
                            .map(|(cx, _, _)| horizontal_window_offset(cx, content_w))
                            .unwrap_or(0.0)
                    }
                    None => 0.0,
                }
            } else {
                0.0
            };
            // Vertical mirror for wrapped leaves: a hoisted vertical scroll state (or a focused
            // caret below the box) shifts the paint origin up by the same stored window the
            // hit-testing adds back. The content-box clip above keeps the spill inside.
            let vertical_window = if soft_wrap {
                let max_off_y = (para.height() - content_h).max(0.0);
                let caret_span = if node.display_focused.get() {
                    let caret = crate::text::field::offset_mapping_for_node(nodes, root_idx, idx)
                        .map(|m| m.original_to_transformed(node.cursor_index.get()))
                        .unwrap_or_else(|| node.cursor_index.get());
                    crate::text::TextLayout::new(para)
                        .get_cursor_position(caret)
                        .map(|(_, cy, ch)| (cy, cy + ch))
                        // A caret at the very end (after a trailing newline) has no cluster to
                        // locate; its span is the paragraph's bottom edge.
                        .or_else(|| {
                            (caret >= para.content_len())
                                .then(|| (para.height(), para.height()))
                        })
                } else {
                    None
                };
                match node
                    .modifier
                    .text_field_scroll_state()
                    .filter(|s| {
                        s.orientation == crate::scroll::overscroll::Orientation::Vertical
                    })
                {
                    Some(state) => {
                        state.write_back_limits(max_off_y, content_h);
                        let reconciled = match caret_span {
                            Some((top, bottom)) => {
                                state.reconcile_vertical(top, bottom, content_h, max_off_y)
                            }
                            None => state.offset.peek().clamp(0.0, max_off_y),
                        };
                        if (reconciled - state.offset.peek()).abs() > 0.001 {
                            state.offset.set(reconciled);
                        }
                        reconciled
                    }
                    None => match caret_span {
                        Some((_, bottom)) => (bottom - content_h).max(0.0).min(max_off_y),
                        None => 0.0,
                    },
                }
            } else {
                0.0
            };
            let text_y = text_y - vertical_window;
            let x_off = match align {
                crate::text::TextAlign::Left
                | crate::text::TextAlign::Justify
                // Resolved before the payload, but a leaf built by hand may carry one.
                | crate::text::TextAlign::Start
                | crate::text::TextAlign::End => content_x,
                crate::text::TextAlign::Center => content_x + slack / 2.0,
                crate::text::TextAlign::Right => content_x + slack,
            } - horizontal_window;
            // The selection highlight.
            if let Some(range) = node
                .registrar
                .borrow()
                .as_ref()
                .cloned()
                .and_then(|reg| reg.selected_range(node.slot_key))
            {
                debug_log!(
                    "[selection] render node={} range={}..{}",
                    node.id,
                    range.start,
                    range.end
                );
                let rects: Vec<_> = if range.start < range.end {
                    // The range is in CONTENT offsets; a truncated paragraph draws in display offsets.
                    para.get_rects_for_range(
                        para.display_offset(range.start)..para.display_offset(range.end),
                        skia_safe::textlayout::RectHeightStyle::Max,
                        skia_safe::textlayout::RectWidthStyle::Max,
                    )
                } else {
                    Vec::new()
                };
                let mut paint = skia_safe::Paint::default();
                // The highlight colour was captured at compose time from `LOCAL_TEXT_SELECTION_COLORS`
                // (a render pass has no CompositionLocal left to read).
                let sel_bg = node.selection_color.get();
                paint.set_color(skia_safe::Color::from_argb(
                    sel_bg.a, sel_bg.r, sel_bg.g, sel_bg.b,
                ));
                for tb in &rects {
                    // The highlight follows the same horizontal mapping as the glyphs.
                    let (left, right) = match transform {
                        Some(t) => (
                            x_off + t.map_x(tb.rect.left, tb.rect.top),
                            x_off + t.map_x(tb.rect.right, tb.rect.top),
                        ),
                        None => (x_off + tb.rect.left, x_off + tb.rect.right),
                    };
                    canvas.draw_rect(
                        skia_safe::Rect::new(
                            left,
                            text_y + tb.rect.top,
                            right,
                            text_y + tb.rect.bottom,
                        ),
                        &paint,
                    );
                }
            }
            match transform {
                Some(t) => {
                    canvas.save();
                    canvas.translate((x_off, text_y));
                    canvas.scale((t.scale_x, 1.0));
                    if t.skew_x.abs() > f32::EPSILON {
                        canvas.skew((t.skew_x, 0.0));
                    }
                    para.paint(canvas, 0.0, 0.0);
                    canvas.restore();
                }
                None => para.paint(canvas, x_off, text_y),
            }
            // The caret, on a focused text-field node, in the M3 caret colour (primary, or error).
            // It is NOT drawn while a non-zero-width selection exists: Compose draws a caret only on
            // a collapsed selection.
            let has_selection = node
                .registrar
                .borrow()
                .as_ref()
                .and_then(|reg| reg.selected_range(node.slot_key))
                .map(|r| r.start < r.end)
                .unwrap_or(false);
            // Focus comes from the compose-time marker first (the container owns focus
            // and the input child reads `display_focused`), falling back to the node's own flag.
            let focused = node.display_focused.get() || node.focused;
            // material3 draws its caret as `showCursor = enabled && !readOnly && …`;
            // `text_field_show_cursor` reads those two off the container's visual element along the parent
            // chain (the same walk the cursor colour below uses) and defaults to true for a bare field,
            // which has neither.
            if focused
                && !has_selection
                && crate::text::field::text_field_show_cursor(nodes, root_idx, idx)
            {
                // The draw-layer handle wins: a blink flip writes it and repaints, so the caret
                // never has to go through composition.
                let cursor_visible_now = match &node.cursor_visible_visual {
                    Some(v) => v.load(std::sync::atomic::Ordering::Relaxed),
                    None => node.cursor_visible.get(),
                };
                if cursor_visible_now {
                    // `cursor_color` lives on the container's TextFieldVisual, resolved at compose
                    // time; the input leaf carries nothing, so looking there falls back to the text
                    // colour. Walk the parent chain to the container, as `offset_mapping_for_node`
                    // does.
                    let cursor = crate::text::field::text_field_visual_color(nodes, root_idx, idx)
                        .unwrap_or(*color);
                    let mut cp = skia_safe::Paint::default();
                    cp.set_color(skia_safe::Color::from_argb(
                        255, cursor.r, cursor.g, cursor.b,
                    ));
                    // M3's `TextFieldDefaults.CursorWidth` is 2 dp. Skia's anti-aliased stroke does
                    // the pixel alignment; Compose additionally snaps odd pixel widths to half pixels,
                    // which is a rasterization detail this renderer leaves to the AA coverage.
                    cp.set_stroke_width(2.0);
                    // Empty text has no glyph to locate, so the caret sits at the paragraph's origin
                    // — which is the RIGHT edge for a right-aligned (RTL) field. M3's caret height is
                    // approximated by the line height; the empty special case inside TextLayout exists
                    // because get_glyph_cluster_at(0) fails too.
                    if content.is_empty() {
                        let ch = font_size * 1.4;
                        let cx = empty_caret_x(align, content_x, content_w);
                        canvas.draw_line(
                            skia_safe::Point::new(cx, content_y),
                            skia_safe::Point::new(cx, content_y + ch),
                            &cp,
                        );
                    } else {
                        // The length is the text's real byte count, and empty text is 0, which is
                        // what the empty case keys on. The mapping table always holds at least the
                        // end-of-text pair, so passing its length for empty text would take the main
                        // path, fail get_by_right(0) and leave the caret invisible.
                        let tl = crate::text::TextLayout::new(para);
                        // The caret index is an editing offset, so it crosses through the
                        // OffsetMapping to a display offset (masked or formatted input shows
                        // different text than it edits). The TextFieldVisual sits on the container.
                        let offset_mapping =
                            crate::text::field::offset_mapping_for_node(nodes, root_idx, idx);
                        let idx = offset_mapping
                            .as_ref()
                            .map(|m| m.original_to_transformed(node.cursor_index.get()))
                            .unwrap_or_else(|| node.cursor_index.get());
                        if let Some((cx, cy, ch)) = tl.get_cursor_position(idx) {
                            // The caret follows the same horizontal mapping as the glyphs.
                            let cx = match transform {
                                Some(t) => t.map_x(cx, cy),
                                None => cx,
                            };
                            debug_log!("[render] cursor pos=({:.0},{:.0}) h={:.0}", cx, cy, ch);
                            canvas.draw_line(
                                skia_safe::Point::new(x_off + cx, text_y + cy),
                                skia_safe::Point::new(x_off + cx, text_y + cy + ch),
                                &cp,
                            );
                        } else {
                            debug_log!(
                                "[render] get_cursor_position returned None for idx={}",
                                node.cursor_index.get()
                            );
                        }
                    }
                } else {
                    debug_log!("[render] cursor_visible is false");
                }
            }
            // The IME composition underline: editing offset to display offset.
            if let Some(comp_range) = node.composing_range.borrow().as_ref()
                && comp_range.start < comp_range.end
            {
                let offset_mapping =
                    crate::text::field::offset_mapping_for_node(nodes, root_idx, idx);
                let (cs, ce) = offset_mapping
                    .as_ref()
                    .map(|m| {
                        (
                            m.original_to_transformed(comp_range.start),
                            m.original_to_transformed(comp_range.end),
                        )
                    })
                    .unwrap_or((comp_range.start, comp_range.end));
                let rects = para.get_rects_for_range(
                    cs..ce,
                    skia_safe::textlayout::RectHeightStyle::Max,
                    skia_safe::textlayout::RectWidthStyle::Max,
                );
                let mut und_paint = skia_safe::Paint::default();
                // The primary captured at compose time. Reading `WiniaTheme::colors()` here would
                // answer the DEFAULT theme, because the CompositionLocal is gone by render time.
                let c = node.composing_color.get();
                und_paint.set_color(skia_safe::Color::from_argb(c.a, c.r, c.g, c.b));
                und_paint.set_stroke_width(1.0);
                for tb in &rects {
                    let r = tb.rect;
                    // The underline follows the glyphs' horizontal mapping.
                    let (left, right) = match transform {
                        Some(t) => (x_off + t.map_x(r.left, 0.0), x_off + t.map_x(r.right, 0.0)),
                        None => (x_off + r.left, x_off + r.right),
                    };
                    canvas.draw_line(
                        skia_safe::Point::new(left, text_y + r.bottom),
                        skia_safe::Point::new(right, text_y + r.bottom),
                        &und_paint,
                    );
                }
            }
            if text_clipped {
                canvas.restore();
            }
        } else {
            draw_text_with_selection(
                canvas,
                content,
                font_size,
                color,
                font_weight,
                font_style,
                content_x,
                content_y,
                content_w,
                content_h,
                max_lines,
                align,
                overflow,
                soft_wrap,
                letter_spacing,
                line_height,
                node.registrar.borrow().as_ref().cloned(),
                node.slot_key,
                node.selection_color.get(),
                transform,
                crate::layout::node::line_height_style_of(node),
                node.layout_direction,
            );
        }
    }

    // ═══ Rich text ═══
    if node.has_richtext_content
        && let Some(para) = node.cached_paragraph.borrow_mut().as_deref_mut()
    {
        // The paragraph parameters travel with the payload now, so the paint side has to make
        // the same decisions the measure side did: a nowrap paragraph keeps its infinite-width
        // layout (re-laying it out at the box width would truncate it), and Center/Right are a
        // paint-origin shift, not a paragraph style (see D-3 in docs/text-review.md).
        let (rich_align, rich_overflow, rich_soft_wrap) = node
            .modifier
            .elements()
            .iter()
            .find_map(|el| match el {
                ModifierElement::RichTextContent {
                    align,
                    overflow,
                    soft_wrap,
                    ..
                } => Some((*align, *overflow, *soft_wrap)),
                _ => None,
            })
            .unwrap_or((
                crate::text::TextAlign::Left,
                crate::text::TextOverflow::Clip,
                true,
            ));
        if rich_soft_wrap {
            para.layout(content_w);
        }
        let drawn_width = if rich_soft_wrap {
            para.max_intrinsic_width()
        } else {
            para.max_width().min(para.max_intrinsic_width())
        };
        let slack = if width_matters_for(rich_soft_wrap, rich_overflow) {
            0.0
        } else {
            content_w - drawn_width
        };
        // Compose's `lineHeightStyle`: the same paint offset the plain leaf uses. The box was
        // trimmed at measure time, so the origin moves by the same amount.
        let rich_paint_dy = crate::layout::node::line_geometry(node, para).paint_dy;
        let rich_x = match rich_align {
            crate::text::TextAlign::Left
            | crate::text::TextAlign::Justify
            | crate::text::TextAlign::Start
            | crate::text::TextAlign::End => content_x,
            crate::text::TextAlign::Center => content_x + slack / 2.0,
            crate::text::TextAlign::Right => content_x + slack,
        };
        // The selection highlight.
        if let Some(range) = node
            .registrar
            .borrow()
            .as_ref()
            .cloned()
            .and_then(|reg| reg.selected_range(node.slot_key))
        {
            let rects: Vec<_> = if range.start < range.end {
                para.get_rects_for_range(
                    para.display_offset(range.start)..para.display_offset(range.end),
                    skia_safe::textlayout::RectHeightStyle::Max,
                    skia_safe::textlayout::RectWidthStyle::Max,
                )
            } else {
                Vec::new()
            };
            let mut paint = skia_safe::Paint::default();
            // The highlight colour was captured at compose time from `LOCAL_TEXT_SELECTION_COLORS`
            // (a render pass has no CompositionLocal left to read).
            let sel_bg = node.selection_color.get();
            paint.set_color(skia_safe::Color::from_argb(
                sel_bg.a, sel_bg.r, sel_bg.g, sel_bg.b,
            ));
            for tb in &rects {
                canvas.draw_rect(
                    skia_safe::Rect::new(
                        rich_x + tb.rect.left,
                        content_y + rich_paint_dy + tb.rect.top,
                        rich_x + tb.rect.right,
                        content_y + rich_paint_dy + tb.rect.bottom,
                    ),
                    &paint,
                );
            }
        }
        // Same clip rule as the plain leaf (T-8): an overflowing rich layout is cut to its
        // content box unless the caller asked for `Visible`.
        let rich_clips = rich_overflow != crate::text::TextOverflow::Visible
            && (para.did_exceed_max_lines()
                || para.longest_line() > content_w + 0.5
                || para.height() > content_h + 0.5);
        if rich_clips {
            canvas.save();
            canvas.clip_rect(
                Rect::new(
                    content_x,
                    content_y,
                    content_x + content_w,
                    content_y + content_h,
                ),
                None,
                Some(false),
            );
        }
        para.paint(canvas, rich_x, content_y + rich_paint_dy);
        if rich_clips {
            canvas.restore();
        }
    }

    // The focus ring: fades in on focus and out on blur, its alpha coming from the interaction
    // source's `focus_indicator_alpha`.
    // It keeps drawing while the blur's fade-out still has alpha above 0, which is what makes the
    // fade smooth. An M3 text-field container has no focus ring; it signals focus through the
    // indicator or outline colour instead.
    let has_tf_container = (node_paint_flags & crate::modifier::PAINT_FLAG_TEXT_FIELD) != 0;
    // NoFocusRing: the component draws its own ring (a Slider rings the thumb, not the component).
    let no_focus_ring = (node_paint_flags & crate::modifier::PAINT_FLAG_NO_FOCUS_RING) != 0;
    let focus_alpha = if (node_paint_flags & crate::modifier::PAINT_FLAG_FOCUSABLE) != 0 {
        node.modifier
            .focusable_interaction()
            .map(|src| src.focus_indicator_alpha_value())
            .unwrap_or(if node.focused { 1.0 } else { 0.0 })
    } else if node.focused {
        1.0
    } else {
        0.0
    };
    // Deferred: the ring sits OUTSIDE the node's own clip (see draw_focus), so it has to be painted
    // after the container clip is restored at the end of this pass. Painting it here clipped the whole
    // ring away on any component that carries Modifier::clip(shape) — IconButton and IconToggleButton
    // both do, and their focus ring was invisible.
    let mut pending_focus_ring = None;
    if !has_tf_container && !no_focus_ring && (node.focused || focus_alpha > 0.001) {
        // The ring follows the component's shape: the nearest Background/Border/Clip shape, falling
        // back to a rectangle. Its colour was captured from the theme at compose time
        // (`node.focus_color`).
        let focus_shape = last_focus_shape_idx
            .and_then(|i| match &node.modifier.elements()[i] {
                ModifierElement::Background { shape, .. }
                | ModifierElement::BackgroundBrush { shape, .. }
                | ModifierElement::Border { shape, .. }
                | ModifierElement::Clip { shape } => Some(shape),
                _ => None,
            })
            .map(|shape| shape.eval())
            .unwrap_or(crate::graphics::Shape::Rectangle);
        // `paint_rect`, not `rect`: the ring hugs the container. Drawing the container's rounded shape on
        // the (possibly grown) node box put a squircle outside the control on the two smallest sizes.
        pending_focus_ring = Some((
            paint_rect,
            focus_shape,
            tf_radii,
            node.focus_color.get(),
            focus_alpha,
        ));
    }

    // Scroll clip + translate
    let mut scrolled = false;
    // Replayed for the focus ring below: the ring is painted after the scroll save is restored (it
    // must escape the container's clip), but it still has to ride the scroll translation and the
    // viewport clip.
    let mut scroll_replay: Option<(Rect, (f32, f32))> = None;
    if scroll_offset_v.is_some() || scroll_offset_h.is_some() {
        // Clipping uses the visible size, taken from a Size or FillMax element where one exists.
        let mut cw = w;
        let mut ch = h;
        for el in node.modifier.elements() {
            match el {
                ModifierElement::Size { width, height } => {
                    if let crate::layout::SizeValue::Length(dw) = width
                        && dw.is_fixed()
                    {
                        cw = dw.to_logical_px();
                    }
                    if let crate::layout::SizeValue::Length(dh) = height
                        && dh.is_fixed()
                    {
                        ch = dh.to_logical_px();
                    }
                }
                ModifierElement::FillMaxWidth { .. } | ModifierElement::FillMaxSize { .. } => {
                    cw = w; // measured width = the filled share of the parent max width
                }
                ModifierElement::FillMaxHeight { .. } => {
                    ch = h;
                }
                _ => {}
            }
        }
        // A scroll container's visible size is the viewport the measure pass wrote back, NOT
        // `measured_size`: that is the content's full height (which `apply_scroll_delta` needs for
        // `max_offset`), and using it stretches the clip rect to the end of the content, so scrolled
        // content draws over later siblings such as a Scaffold's bottom bar.
        // A PLAIN container's clip is its own box (padding included): the scroll range is computed
        // against the node's height, so clipping to the padding-deducted viewport hid the last
        // `pad_bottom` pixels the range allows into view - measured with `padding(16)`: the bottom
        // 16 px of the last card could never be shown, no matter how far the list scrolled.
        // A LAZY list is different: its measured size is the CONTENT, and the viewport field is the
        // real one, so it keeps using it.
        let plain = node.modifier.lazy_scroll_content_height().is_none();
        if node.scroll_viewport_height > 0.0 {
            ch = if plain {
                h
            } else {
                node.scroll_viewport_height
            };
        }
        if node.scroll_viewport_width > 0.0 {
            cw = if plain { w } else { node.scroll_viewport_width };
        }
        let mut clip_rect = Rect::new(x, y, x + cw, y + ch);
        // Compose's `clipScrollableContainer`: the main axis is clipped to the container, the cross
        // axis keeps MAX_SUPPORTED_ELEVATION (30 dp) so a shadow drawn on that axis is not cut.
        if let Some(vertical) = node.modifier.clip_scrollable_vertical() {
            let slack = 30.0 * crate::runtime::density::current_density().density;
            clip_rect = if vertical {
                Rect::new(x - slack, y, x + cw + slack, y + ch)
            } else {
                Rect::new(x, y - slack, x + cw, y + ch + slack)
            };
        }
        let mut dx = -scroll_offset_h.unwrap_or(0.0);
        let mut dy = -scroll_offset_v.unwrap_or(0.0);
        // Overscroll pulls the content past the edge; the clip above keeps it inside the viewport,
        // so the pull reads as the content shifting and the gap it is pulled from.
        if let Some(effect) = node.modifier.overscroll_effect()
            && !node.scroll_reverse
        {
            let pull = effect.stretch();
            if scroll_offset_v.is_some() {
                dy -= pull;
            }
            if scroll_offset_h.is_some() {
                dx -= pull;
            }
        }
        canvas.save();
        canvas.clip_rect(clip_rect, None, Some(false));
        canvas.translate((dx, dy));
        scrolled = true;
        scroll_replay = Some((clip_rect, (dx, dy)));
    }

    // Walk the children; a backdrop node still paints its own content above the blur.
    //
    // Paint order is tree order unless a child sets `Modifier::z_index`, in which case the children
    // are stably sorted by z (higher z paints later and covers its siblings, and hit testing walks
    // the same order backwards; see `paint_order`). A node that uses no z takes the ordinary path
    // with no extra work.
    if node.children_have_z {
        for child in crate::layout::node::paint_order(nodes, &node.children) {
            render_pass1(nodes, root_idx, child, canvas, x, y, false, rootless);
        }
    } else {
        for &child in &node.children {
            render_pass1(nodes, root_idx, child, canvas, x, y, false, rootless);
        }
    }

    // Item exit ghosts belong to this container: drawing them here keeps the container's scroll
    // clip and translate (Lazy) and avoids the process-global store painting into other windows.
    if let Some(host) = &item_host
        && !CAPTURING_ITEM.with(|c| c.get())
    {
        draw_host_exits(canvas, host);
    }

    // Inner shadow: painted ABOVE the content (Compose's appearance draws it after the shape fill
    // and its children) and clipped to the shape.
    if (node.modifier.paint_flags() & crate::modifier::PAINT_FLAG_INNER_SHADOW) != 0 {
        #[cfg(feature = "fps")]
        crate::fps::note_modifier_scan();
        for el in node.modifier.elements() {
        if let ModifierElement::InnerShadow {
            shape,
            color,
            blur,
            offset_x,
            offset_y,
        } = el
        {
            let shape = shape.eval();
            draw_inner_shadow(
                canvas, paint_rect, &shape, color, *blur, *offset_x, *offset_y,
            );
            }
        }
    }

    // Ripple indication — above content, inside shape/scroll clipping. `paint_rect`, so the ripple
    // matches the container that was painted: a node grown to the 48 dp touch target paints its 40 dp
    // container, and a ripple spanning the node would spill outside it.
    draw_ripple(
        node,
        canvas,
        paint_rect.x(),
        paint_rect.y(),
        paint_rect.width(),
        paint_rect.height(),
        rect.x(),
        rect.y(),
        last_ripple_shape_idx,
    );

    // Wrapping draw nodes, after half (exp/draw-wrap-node): above children and
    // above ripple, inside the scroll translate (same stack as ripple — the node
    // follows scrolled content). This is the slot a future RippleNode migration
    // would use; the enum Ripple path stays untouched.
    if (node_paint_flags & crate::modifier::PAINT_FLAG_DRAW) != 0 {
        for wrap_node in node.modifier.draw_wrap_nodes() {
            wrap_node.draw_after(canvas, rect, &node.modifier);
        }
    }

    if scrolled {
        canvas.restore();
    }

    if clipped {
        canvas.restore();
    }

    // The focus ring, outside the container clip but still inside the scroll viewport and the
    // graphics-layer effects.
    if let Some((ring_rect, ring_shape, ring_radii, ring_color, ring_alpha)) = pending_focus_ring {
        let replayed = scroll_replay.is_some();
        if let Some((clip_rect, (dx, dy))) = scroll_replay {
            canvas.save();
            canvas.clip_rect(clip_rect, None, Some(false));
            canvas.translate((dx, dy));
        }
        draw_focus(
            canvas,
            ring_rect,
            &ring_shape,
            ring_radii,
            ring_color,
            ring_alpha,
            2.0,
        );
        if replayed {
            canvas.restore();
        }
    }

    if blur_radius.is_some() {
        canvas.restore();
    }

    if gl_saved {
        canvas.restore();
    }
    drop(modulate_guard);

    // Flight morph restores (LIFO: the outermost block restores last).
    if tf_layered {
        canvas.restore();
    }
    if tf_saved {
        canvas.restore();
    }
}

/// A ripple, drawn the way v1's `ripple.rs` did:
///
/// - Two layers. The background layer (also the hover/focus state layer) is a circle at the node's
///   centre with radius half the diagonal, so its diameter is the diagonal. The foreground layer is
///   a solid circle at the press point with radius `diagonal * progress`.
/// - The foreground layer is clipped to the background's extent and shape: bounded means the node's
///   shape, unbounded means the background circle, so a ripple never escapes the background layer.
/// - The state layer's alpha is animated, and the animation system drives each layer's spread and
///   fade.
/// `x, y, w, h` describe the CONTAINER — the node's box minus its own minimum-interactive inset — which is
/// what the halo and the clip use. `node_x, node_y` are the node's own origin: the recorded press point is
/// node-local, so the spreading foreground must be drawn from there or it lands inset by that same amount.
pub(super) fn draw_ripple(
    node: &LayoutNode,
    canvas: &Canvas,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    node_x: f32,
    node_y: f32,
    last_ripple_shape_idx: Option<usize>,
) {
    if (node.modifier.paint_flags() & crate::modifier::PAINT_FLAG_RIPPLE) == 0 {
        return;
    }
    #[cfg(feature = "fps")]
    crate::fps::note_modifier_scan();
    for el in node.modifier.elements() {
        let ModifierElement::Ripple {
            source,
            color,
            bounded,
            shape,
            state_layer_diameter,
        } = el
        else {
            continue;
        };
        // The colour and the halo diameter are carriers: evaluated once for this paint, then shared by
        // the background layer and every spreading foreground layer.
        let color = color.eval();

        let diagonal = (w * w + h * h).sqrt();
        // The BACKGROUND state layer is winia's own two-layer model: a circle at the node's centre whose
        // diameter is the node's DIAGONAL — unless the component named one (Compose's `ripple(bounded, radius)`,
        // which material3's checkbox and radio use for their 40 dp `StateLayerSize`, smaller than their 48 dp
        // node). The spreading FOREGROUND layer is unaffected by it: its radius always grows to the node's
        // diagonal, so a press near a corner still covers the control.
        let layer_radius = state_layer_diameter
            .as_ref()
            .map(|d| d.eval() / 2.0)
            .unwrap_or(diagonal / 2.0);
        let rect = Rect::new(x, y, x + w, y + h);

        // Bounded ripples clip to the ripple's shape. An explicit shape wins (a Button passes its
        // container shape, so an Outlined or Text button still clips to the pill even with no
        // background element); otherwise the shape comes from the nearest Background/Border in the
        // chain, which keeps a plain clickable plus ripple usable.
        let mut clipped = false;
        if *bounded {
            let clip_shape = shape.clone().map(|shape| shape.eval()).or_else(|| {
                last_ripple_shape_idx.and_then(|i| match &node.modifier.elements()[i] {
                    ModifierElement::Background { shape, .. }
                    | ModifierElement::BackgroundBrush { shape, .. }
                    | ModifierElement::Border { shape, .. } => Some(shape.eval()),
                    _ => None,
                })
            });
            canvas.save();
            clipped = true;
            match clip_shape {
                Some(crate::graphics::Shape::RoundedRect { corner_radius }) => {
                    canvas.clip_rrect(
                        skia_safe::RRect::new_rect_xy(rect, corner_radius, corner_radius),
                        None,
                        Some(false),
                    );
                }
                Some(crate::graphics::Shape::TopRoundedRect { radius }) => {
                    let rr = skia_safe::RRect::new_rect_radii(
                        rect,
                        &[
                            skia_safe::Vector::new(radius, radius),
                            skia_safe::Vector::new(radius, radius),
                            skia_safe::Vector::new(0.0, 0.0),
                            skia_safe::Vector::new(0.0, 0.0),
                        ],
                    );
                    canvas.clip_rrect(rr, None, Some(false));
                }
                Some(crate::graphics::Shape::Pill) => {
                    let r = rect.width().min(rect.height()) / 2.0;
                    canvas.clip_rrect(skia_safe::RRect::new_rect_xy(rect, r, r), None, Some(false));
                }
                Some(crate::graphics::Shape::Circle) => {
                    // Circle == Pill (see the fill path): percent-50 corners, so a
                    // non-square box is a stadium, not an ellipse.
                    let r = rect.width().min(rect.height()) / 2.0;
                    canvas.clip_rrect(RRect::new_rect_xy(rect, r, r), None, Some(false));
                }
                // The press morph's shape. WITHOUT this arm the catch-all below clipped the
                // ripple to the full RECT, so while a Button morphed its corner the ripple kept
                // painting the square corners the container had already given up.
                Some(crate::graphics::Shape::PillToRounded { corner_radius, t }) => {
                    let percent = rect.width().min(rect.height()) / 2.0;
                    let r = percent + (corner_radius - percent) * t;
                    canvas.clip_rrect(RRect::new_rect_xy(rect, r, r), None, Some(false));
                }
                Some(crate::graphics::Shape::RightRoundedRect { radius }) => {
                    canvas.clip_rrect(rrect_right_rounded(rect, radius), None, Some(false));
                }
                Some(crate::graphics::Shape::LeftRoundedRect { radius }) => {
                    canvas.clip_rrect(rrect_left_rounded(rect, radius), None, Some(false));
                }
                Some(crate::graphics::Shape::Corners {
                    top_left,
                    top_right,
                    bottom_right,
                    bottom_left,
                }) => {
                    canvas.clip_rrect(
                        rrect_corners(rect, top_left, top_right, bottom_right, bottom_left),
                        None,
                        Some(false),
                    );
                }
                // NO wildcard arm here on purpose, and this is the guard that was missing: a
                // `_ =>` clipped every shape it did not recognise to the full RECT, so when
                // `PillToRounded` was added for the press morph the ripple silently went on
                // painting the square corners the container had already given up. Listing the
                // two cases that really mean "no rounding" turns the next new `Shape` into a
                // compile error at this line instead.
                Some(crate::graphics::Shape::Rectangle) | None => {
                    canvas.clip_rect(rect, None, Some(false));
                }
            }
        } else {
            // unbounded: the foreground layer is CLIPPED to the background circle — winia's two-layer rule, and
            // the missing clip is what made a spread wider than its own halo appear. The background circle is
            // the halo (`state_layer_diameter` when the component named one, the node's diagonal otherwise).
            let r = layer_radius;
            canvas.save();
            clipped = true;
            canvas.clip_rrect(
                skia_safe::RRect::new_oval(Rect::from_xywh(
                    x + w / 2.0 - r,
                    y + h / 2.0 - r,
                    r * 2.0,
                    r * 2.0,
                )),
                None,
                Some(false),
            );
        }

        // State layer: a filled circle at the node's centre. Its radius is the explicit one when the ripple
        // named it (`ripple(bounded, radius)`), otherwise the node's diagonal (the original behaviour).
        let state_alpha = source.hover_opacity_value() + source.focus_opacity_value();
        if state_alpha > 0.0 {
            let mut paint = skia_safe::Paint::default();
            paint.set_anti_alias(true);
            paint.set_color(skia_safe::Color::from_argb(
                (color.a as f32 * state_alpha) as u8,
                color.r,
                color.g,
                color.b,
            ));
            canvas.draw_circle(
                skia_safe::Point::new(x + w / 2.0, y + h / 2.0),
                layer_radius,
                &paint,
            );
        }

        // ── The foreground layer: a solid circle at the press point, radius
        //    `diagonal * progress` (v1's draw_circle). Its diameter is twice the diagonal, so a
        //    press near a corner still covers the whole component. ──
        //
        // The centre is stored in the node's local coordinates (`press_interaction_down` already
        // converted from scene coordinates), and the canvas coordinate is the layout origin plus
        // that. An ancestor's scroll translation and the node's own graphics-layer transform are
        // both already on the canvas, so the ripple follows the node through a scroll or a transform
        // animation without ever leaving the button.
        for layer in source.ripple_layers() {
            let progress = layer.progress.peek();
            let opacity = layer.opacity.peek();
            // Foreground radius = the background layer's diameter x progress, i.e. the foreground grows until
            // it fills the background circle; the clip above then holds it there. With a derived halo that
            // diameter is the node's diagonal (the original behaviour), with a named 40 dp halo it is 40 dp.
            let r = layer_radius * 2.0 * progress;
            if r <= 0.0 || opacity <= 0.0 {
                continue;
            }
            let mut paint = skia_safe::Paint::default();
            paint.set_anti_alias(true);
            paint.set_color(skia_safe::Color::from_argb(
                (color.a as f32 * opacity) as u8,
                color.r,
                color.g,
                color.b,
            ));
            // The press point is node-local, so the foreground spreads from the NODE origin, not the
            // container's — using the container's put the whole layer inset by the same offset.
            canvas.draw_circle(
                skia_safe::Point::new(node_x + layer.center.0, node_y + layer.center.1),
                r,
                &paint,
            );
        }

        if clipped {
            canvas.restore();
        }
    }
}
