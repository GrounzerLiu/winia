use super::helpers::*;
use super::text_field::*;
use super::*;

// ── Visual Modifier rendering (Background / Border / TextContent) ──

pub(super) struct TextParams<'a> {
    pub(super) content: &'a str,
    pub(super) font_size: f32,
    pub(super) color: &'a crate::graphics::Color,
    pub(super) font_weight: crate::text::FontWeight,
    pub(super) font_style: crate::text::FontSlant,
    pub(super) max_lines: usize,
    pub(super) align: crate::text::TextAlign,
    pub(super) overflow: crate::text::TextOverflow,
    pub(super) soft_wrap: bool,
    pub(super) letter_spacing: f32,
    pub(super) line_height: Option<f32>,
}

/// Single-layer shadow drawing — strictly aligned with Compose `DropShadowPainter`:
/// 1. Alpha8 offscreen canvas (expanded bounds = radius×2 + spread×2 — Compose outset)
/// 2. Draw the **black** shape (BlurMaskFilter(radius) approximation: sigma = radius×0.3535,
///    Skia kBlurRadiusToSigma=1/√8; when spread>0, Fill + Stroke in two passes)
///    — the Alpha8 canvas only writes alpha (black shape → alpha shape)
/// 3. drawImage with paint: colorFilter = Blend(color, SrcIn) (equivalent to Compose
///    ColorFilter.tint — keeps the alpha shape, tinted to color) + alpha (overall opacity)
/// 4. Translate by offset (Compose onDrawShadow: offset = -(radius+spread))
/// graphicsLayer transform sequence: transformOrigin (pivot = node absolute position + offset)
/// → translate → 2D/3D transform → translate back. Shared by shadow drawing and content drawing.
pub(super) fn apply_gl_transform(
    canvas: &Canvas,
    gl: &crate::graphics::GraphicsLayerParams,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) {
    // Pivot = node absolute position + transformOrigin offset (drawing uses absolute coordinates —
    // translating only (px,py) would leave the rotation center at a position relative to the window origin)
    let (px, py) = (w * gl.transform_origin.0, h * gl.transform_origin.1);
    let (pivot_x, pivot_y) = (x + px, y + py);
    canvas.translate((gl.translation_x, gl.translation_y));
    canvas.translate((pivot_x, pivot_y));
    // 3D rotation (rotationX/Y + cameraDistance perspective): assembled into a single 4x4 matrix
    // (scale → rotationZ → rotationY → rotationX → camera perspective)
    match build_gl_3d_matrix(gl, w, h) {
        Some(m) => {
            canvas.concat_44(&m);
        }
        None => {
            canvas.scale((gl.scale_x, gl.scale_y));
            canvas.rotate(gl.rotation_z, None);
        }
    }
    canvas.translate((-pivot_x, -pivot_y));
}

/// graphicsLayer 3D transform matrix (rotationX/Y + cameraDistance perspective).
/// Order: scale → rotationZ → rotationY → rotationX → camera perspective
/// (matrix left-multiply order matches Compose RenderNode; the caller is responsible for translating to the pivot first).
/// Returns None when there is no 3D rotation (takes the 2D path).
pub(super) fn build_gl_3d_matrix(
    gl: &crate::graphics::GraphicsLayerParams,
    w: f32,
    h: f32,
) -> Option<skia_safe::M44> {
    if gl.rotation_x == 0.0 && gl.rotation_y == 0.0 {
        return None;
    }
    // The camera perspective projection must be **left-multiplied** into the combined matrix (P·Rx·Ry·Rz·S):
    // set_rc(3,2) alone only touches row w, column z; a 2D point always has z = 0 → the perspective never takes effect
    // (the root cause of the camera distance being ineffective). Left-multiplied, the w row automatically folds out coefficients such as -sinθ/cam.
    // Effective camera distance lower bound = max(view width, height) (Compose docs: cameraDistance
    // should be ≥ the view size): the default 8 is too small for a 170dp card; the near edge z' would exceed the camera →
    // w goes negative → the card "flies away". A half size under large combined rotationX+rotationY angles
    // can still go out of bounds (z' ≤ h/2 + w/2), so max(w,h) guarantees w>0 at any angle.
    // ⚠ The clamp is estimated for a center pivot — edge distances differ with a custom transformOrigin.
    // Camera values below the lower bound uniformly appear as the maximum reasonable perspective.
    let effective_cam = gl.camera_distance.max(w.max(h)).max(1.0);
    let mut persp = skia_safe::M44::new_identity();
    persp.set_rc(3, 2, -1.0 / effective_cam);
    let mut m = persp;
    if gl.rotation_z != 0.0 {
        m = skia_safe::M44::concat(
            &m,
            &skia_safe::M44::rotate(
                skia_safe::V3::new(0.0, 0.0, 1.0),
                gl.rotation_z.to_radians(),
            ),
        );
    }
    if gl.rotation_y != 0.0 {
        m = skia_safe::M44::concat(
            &m,
            &skia_safe::M44::rotate(
                skia_safe::V3::new(0.0, 1.0, 0.0),
                gl.rotation_y.to_radians(),
            ),
        );
    }
    if gl.rotation_x != 0.0 {
        m = skia_safe::M44::concat(
            &m,
            &skia_safe::M44::rotate(
                skia_safe::V3::new(1.0, 0.0, 0.0),
                gl.rotation_x.to_radians(),
            ),
        );
    }
    // Scale is the innermost layer (scale first, then rotate — Compose transform order)
    let mut s = skia_safe::M44::new_identity();
    s.set_scale(gl.scale_x, gl.scale_y, 1.0);
    m = skia_safe::M44::concat(&m, &s);
    Some(m)
}

thread_local! {
    /// Multiplicative per-draw alpha used by `CompositingStrategy::ModulateAlpha` when a
    /// subtree consists solely of alpha-aware primitives (skipping an offscreen `save_layer`).
    static MODULATE_ALPHA: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
}

pub(super) fn current_modulate_alpha() -> f32 {
    MODULATE_ALPHA.with(|c| c.get())
}

pub(super) fn modulate_alpha(alpha: f32) -> f32 {
    let m = current_modulate_alpha();
    if m >= 1.0 {
        alpha.clamp(0.0, 1.0)
    } else {
        (alpha.clamp(0.0, 1.0) * m).clamp(0.0, 1.0)
    }
}

pub(super) fn modulate_color(color: &crate::graphics::Color) -> crate::graphics::Color {
    let m = current_modulate_alpha();
    if m >= 1.0 {
        *color
    } else {
        crate::graphics::Color::from_argb(
            ((color.a as f32 * m).round().clamp(0.0, 255.0)) as u8,
            color.r,
            color.g,
            color.b,
        )
    }
}

pub(super) struct ModulateAlphaGuard {
    previous: Option<f32>,
}

impl ModulateAlphaGuard {
    pub(super) fn push(factor: f32) -> Self {
        let previous = MODULATE_ALPHA.with(|c| {
            let prev = c.get();
            c.set((prev * factor.clamp(0.0, 1.0)).clamp(0.0, 1.0));
            prev
        });
        Self { previous: Some(previous) }
    }

    pub(super) fn inactive() -> Self {
        Self { previous: None }
    }
}

impl Drop for ModulateAlphaGuard {
    fn drop(&mut self) {
        if let Some(prev) = self.previous {
            MODULATE_ALPHA.with(|c| c.set(prev));
        }
    }
}

/// Whether the layer needs an offscreen `save_layer`: a colour filter, alpha, a render effect, or
/// `CompositingStrategy::Offscreen` (blend modes and group opacity need a real offscreen).
/// `ModulateAlpha` is handled at paint time in `render_pass1` when the subtree only contains
/// alpha-aware primitives; otherwise it conservatively falls back to a layer.
pub(super) fn graphics_layer_needs_layer(gl: &crate::graphics::GraphicsLayerParams) -> bool {
    gl.color_filter.is_some()
        || gl.alpha < 1.0
        || gl.render_effect.is_some()
        || gl.compositing == crate::graphics::CompositingStrategy::Offscreen
}

/// Whether a `graphics_layer` applies no visual effect, clip, shadow, or transform at all.
pub(super) fn graphics_layer_is_identity(gl: &crate::graphics::GraphicsLayerParams) -> bool {
    !graphics_layer_needs_layer(gl)
        && !gl.clip
        && gl.shadow_elevation <= 0.0
        && gl.translation_x == 0.0
        && gl.translation_y == 0.0
        && gl.scale_x == 1.0
        && gl.scale_y == 1.0
        && gl.rotation_x == 0.0
        && gl.rotation_y == 0.0
        && gl.rotation_z == 0.0
}

/// The knee of the elevation compression curve: the asymptote is ELEVATION_KNEE + 1.
pub(super) const ELEVATION_KNEE: f32 = 16.0;

/// The compressed Z handed to Skia: (K+1)·e/(K+e) with K = ELEVATION_KNEE.
///
/// f(0) = 0, f(1) = 1 (the smallest Material step keeps its physical size), monotonic, and bounded
/// by K+1, so a huge or animated value can never make the shadow run away. Not applied to the
/// colour alpha: Skia's ambient/spot strength is the configured colour's alpha, and the curve only
/// changes the geometry (offset, blur, scale).
pub(super) fn compressed_elevation(elevation: f32) -> f32 {
    if !elevation.is_finite() || elevation <= 0.0 {
        return 0.0;
    }
    (ELEVATION_KNEE + 1.0) * elevation / (ELEVATION_KNEE + elevation)
}

/// GraphicsLayer shadow: uses Skia `SkShadowUtils::draw_shadow` to draw a true
/// ambient + spot shadow. elevation is the Z height in Compose semantics; no more manual conversion of
/// blur radius or spot offset; the light parameters are centralized here for later calibration of platform differences.
///
/// The elevation is COMPRESSED before it becomes Skia's Z (see compressed_elevation): Compose's
/// physical Z makes every extra dp grow the shadow about linearly (Skia's spot blur and offset
/// scale with z/(600-z)), while Material's token ladder 1/3/6/8/12 already expects diminishing
/// visual steps. The curve keeps 0 at 0, leaves 1 dp at 1.0, and maps 8/16/24 dp to 5.67/8.5/10.2,
/// so the top of the ladder no longer dwarfs the bottom. This is a deliberate deviation from
/// Compose; it lives here so every consumer (Modifier::shadow, Surface, Card, Button, FAB) gets the
/// same curve, and no component compresses twice.
pub(super) fn draw_elevation_shadow(
    canvas: &Canvas,
    rect: Rect,
    shape: &crate::graphics::Shape,
    elevation: f32,
    ambient_color: crate::graphics::Color,
    spot_color: crate::graphics::Color,
) {
    let elevation = compressed_elevation(elevation);
    if elevation <= 0.0 {
        return;
    }

    let path = shadow_path(rect, shape);
    let z_plane = (0.0, 0.0, elevation);
    // The light sits directly above the component's centre, so the shadow falls straight down with no
    // horizontal bias — Compose's own appearance (Android's spot shadow is a vertical skirt). It used to be
    // `(270, 0, 600)`: off to one side AND level with the object, which threw the shadow up and sideways.
    // Measured on a 60x40 box with an 8 dp shadow (`tests/shadow_direction.rs`): the sample 12 px ABOVE the box
    // was 216 grey while the one 12 px below stayed pure white. Skia's spot shadow moves AWAY from the light, so
    // in canvas coordinates (y down) a light above the object is a NEGATIVE y: `(0, -600, 600)` puts the skirt
    // below, and `+600` moves the shadow further up instead (measured: 206 above, white below).
    let light_pos = (0.0, -600.0, 600.0);
    let light_radius = 800.0;
    skia_safe::utils::shadow_utils::draw_shadow(
        canvas,
        &path,
        z_plane,
        light_pos,
        light_radius,
        skia_color(ambient_color),
        skia_color(spot_color),
        None,
    );
}

/// `RRect` rounded on the two RIGHT corners only (upper-right + lower-right).
/// Skia's `new_rect_radii` corner order is UL, UR, LR, LL.
pub(super) fn rrect_right_rounded(rect: Rect, r: f32) -> RRect {
    RRect::new_rect_radii(
        rect,
        &[
            skia_safe::Vector::new(0.0, 0.0),
            skia_safe::Vector::new(r, r),
            skia_safe::Vector::new(r, r),
            skia_safe::Vector::new(0.0, 0.0),
        ],
    )
}

/// `RRect` rounded on the two LEFT corners only (upper-left + lower-left).
pub(super) fn rrect_left_rounded(rect: Rect, r: f32) -> RRect {
    RRect::new_rect_radii(
        rect,
        &[
            skia_safe::Vector::new(r, r),
            skia_safe::Vector::new(0.0, 0.0),
            skia_safe::Vector::new(0.0, 0.0),
            skia_safe::Vector::new(r, r),
        ],
    )
}

/// `RRect` with an independent radius per corner, in Skia's order (upper-left, upper-right,
/// lower-right, lower-left) — the render half of [`crate::graphics::Shape::Corners`].
pub(super) fn rrect_corners(
    rect: Rect,
    top_left: f32,
    top_right: f32,
    bottom_right: f32,
    bottom_left: f32,
) -> RRect {
    RRect::new_rect_radii(
        rect,
        &[
            skia_safe::Vector::new(top_left, top_left),
            skia_safe::Vector::new(top_right, top_right),
            skia_safe::Vector::new(bottom_right, bottom_right),
            skia_safe::Vector::new(bottom_left, bottom_left),
        ],
    )
}

pub(super) fn shadow_path(rect: Rect, shape: &crate::graphics::Shape) -> skia_safe::Path {
    match shape {
        crate::graphics::Shape::Rectangle => skia_safe::Path::rect(rect, None),
        crate::graphics::Shape::RoundedRect { corner_radius } => skia_safe::Path::rrect(
            RRect::new_rect_xy(rect, *corner_radius, *corner_radius),
            None,
        ),
        crate::graphics::Shape::PillToRounded { corner_radius, t } => {
            let percent = rect.width().min(rect.height()) / 2.0;
            let r = percent + (*corner_radius - percent) * *t;
            skia_safe::Path::rrect(RRect::new_rect_xy(rect, r, r), None)
        }
        crate::graphics::Shape::TopRoundedRect { radius } => {
            let rr = RRect::new_rect_radii(
                rect,
                &[
                    skia_safe::Vector::new(*radius, *radius),
                    skia_safe::Vector::new(*radius, *radius),
                    skia_safe::Vector::new(0.0, 0.0),
                    skia_safe::Vector::new(0.0, 0.0),
                ],
            );
            skia_safe::Path::rrect(rr, None)
        }
        crate::graphics::Shape::RightRoundedRect { radius } => {
            skia_safe::Path::rrect(rrect_right_rounded(rect, *radius), None)
        }
        crate::graphics::Shape::LeftRoundedRect { radius } => {
            skia_safe::Path::rrect(rrect_left_rounded(rect, *radius), None)
        }
        crate::graphics::Shape::Corners {
            top_left,
            top_right,
            bottom_right,
            bottom_left,
        } => skia_safe::Path::rrect(
            rrect_corners(rect, *top_left, *top_right, *bottom_right, *bottom_left),
            None,
        ),
        crate::graphics::Shape::Pill => {
            let radius = rect.width().min(rect.height()) / 2.0;
            skia_safe::Path::rrect(RRect::new_rect_xy(rect, radius, radius), None)
        }
        crate::graphics::Shape::Circle => {
            // Compose's `CircleShape` IS `RoundedCornerShape(50)`: a percent corner
            // evaluated against the box, so a non-square box gives a stadium — not
            // a true circle (which leaves the box mostly unpainted) and not an
            // ellipse. Identical to `Pill`, as in Compose.
            let radius = rect.width().min(rect.height()) / 2.0;
            skia_safe::Path::rrect(RRect::new_rect_xy(rect, radius, radius), None)
        }
    }
}

/// Single-layer shadow drawing — strictly follows the reference implementation (D:\winia shadow drawing):
/// 1. Offscreen surface = **content size** (no outset)
/// 2. Draw the white shape (including the spread outer stroke) to the offscreen
/// 3. draw_paint(SrcIn) tints it into the shadow color (transparent areas stay transparent)
/// 4. Main canvas draw_image + ImageFilter::blur (**blur is applied at draw time** —
///    no offscreen edge clamp/crop) + CropRect to bound the blur input range
///    (content rect ± pad — the blur can overflow the image bounds correctly)
/// 5. The offset is applied at the draw_image position (reference implementation: y + shadow_offset)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ShadowMaskKey {
    w_px: i32,
    h_px: i32,
    shape_hash: u64,
    spread_bits: u32,
    argb: [u8; 4],
    alpha_bits: u32,
}

fn shadow_shape_key(shape: &crate::graphics::Shape) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match shape {
        crate::graphics::Shape::Rectangle => 0u8.hash(&mut h),
        crate::graphics::Shape::RoundedRect { corner_radius } => {
            1u8.hash(&mut h);
            corner_radius.to_bits().hash(&mut h);
        }
        crate::graphics::Shape::PillToRounded { corner_radius, t } => {
            2u8.hash(&mut h);
            corner_radius.to_bits().hash(&mut h);
            t.to_bits().hash(&mut h);
        }
        crate::graphics::Shape::TopRoundedRect { radius } => {
            3u8.hash(&mut h);
            radius.to_bits().hash(&mut h);
        }
        crate::graphics::Shape::RightRoundedRect { radius } => {
            4u8.hash(&mut h);
            radius.to_bits().hash(&mut h);
        }
        crate::graphics::Shape::LeftRoundedRect { radius } => {
            5u8.hash(&mut h);
            radius.to_bits().hash(&mut h);
        }
        crate::graphics::Shape::Corners {
            top_left,
            top_right,
            bottom_right,
            bottom_left,
        } => {
            6u8.hash(&mut h);
            top_left.to_bits().hash(&mut h);
            top_right.to_bits().hash(&mut h);
            bottom_right.to_bits().hash(&mut h);
            bottom_left.to_bits().hash(&mut h);
        }
        crate::graphics::Shape::Pill => 7u8.hash(&mut h),
        crate::graphics::Shape::Circle => 8u8.hash(&mut h),
    }
    h.finish()
}

fn draw_shadow_mask_shape(
    sc: &skia_safe::Canvas,
    local: Rect,
    shape: &crate::graphics::Shape,
    paint: &skia_safe::Paint,
) {
    match shape {
        crate::graphics::Shape::Rectangle => {
            sc.draw_rect(local, paint);
        }
        crate::graphics::Shape::RoundedRect { corner_radius } => {
            sc.draw_rrect(
                RRect::new_rect_xy(local, *corner_radius, *corner_radius),
                paint,
            );
        }
        crate::graphics::Shape::PillToRounded { corner_radius, t } => {
            let percent = local.width().min(local.height()) / 2.0;
            let r = percent + (*corner_radius - percent) * *t;
            sc.draw_rrect(RRect::new_rect_xy(local, r, r), paint);
        }
        crate::graphics::Shape::TopRoundedRect { radius } => {
            let rr = RRect::new_rect_radii(
                local,
                &[
                    skia_safe::Vector::new(*radius, *radius),
                    skia_safe::Vector::new(*radius, *radius),
                    skia_safe::Vector::new(0.0, 0.0),
                    skia_safe::Vector::new(0.0, 0.0),
                ],
            );
            sc.draw_rrect(rr, paint);
        }
        crate::graphics::Shape::RightRoundedRect { radius } => {
            sc.draw_rrect(rrect_right_rounded(local, *radius), paint);
        }
        crate::graphics::Shape::LeftRoundedRect { radius } => {
            sc.draw_rrect(rrect_left_rounded(local, *radius), paint);
        }
        crate::graphics::Shape::Corners {
            top_left,
            top_right,
            bottom_right,
            bottom_left,
        } => {
            sc.draw_rrect(
                rrect_corners(local, *top_left, *top_right, *bottom_right, *bottom_left),
                paint,
            );
        }
        crate::graphics::Shape::Pill | crate::graphics::Shape::Circle => {
            let r = local.width().min(local.height()) / 2.0;
            sc.draw_rrect(RRect::new_rect_xy(local, r, r), paint);
        }
    }
}

#[derive(Default)]
struct ShadowMaskCache {
    map: std::collections::HashMap<ShadowMaskKey, (skia_safe::Image, usize)>,
    order: std::collections::VecDeque<ShadowMaskKey>,
    bytes: usize,
}

const MAX_SHADOW_MASKS: usize = 64;
const MAX_SHADOW_MASK_BYTES: usize = 16 * 1024 * 1024;

thread_local! {
    static SHADOW_MASK_CACHE: std::cell::RefCell<ShadowMaskCache> =
        std::cell::RefCell::new(ShadowMaskCache::default());
}

fn shadow_cache_get(key: &ShadowMaskKey) -> Option<skia_safe::Image> {
    SHADOW_MASK_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        let img = cache.map.get(key).map(|(img, _)| img.clone())?;
        if let Some(pos) = cache.order.iter().position(|k| k == key) {
            cache.order.remove(pos);
            cache.order.push_back(*key);
        }
        Some(img)
    })
}

fn shadow_cache_insert(key: ShadowMaskKey, img: skia_safe::Image, bytes: usize) {
    SHADOW_MASK_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some((_, old_bytes)) = cache.map.remove(&key) {
            cache.bytes = cache.bytes.saturating_sub(old_bytes);
            if let Some(pos) = cache.order.iter().position(|k| k == &key) {
                cache.order.remove(pos);
            }
        }
        cache.bytes = cache.bytes.saturating_add(bytes);
        cache.map.insert(key, (img, bytes));
        cache.order.push_back(key);
        while cache.map.len() > MAX_SHADOW_MASKS || cache.bytes > MAX_SHADOW_MASK_BYTES {
            let Some(oldest) = cache.order.pop_front() else {
                break;
            };
            if cache.map.len() == 1 {
                break;
            }
            if let Some((_, old_bytes)) = cache.map.remove(&oldest) {
                cache.bytes = cache.bytes.saturating_sub(old_bytes);
            }
        }
    })
}

pub(super) fn draw_shadow_layer(
    canvas: &Canvas,
    rect: Rect,
    shape: &crate::graphics::Shape,
    params: &crate::graphics::ShadowParams,
) {
    use skia_safe::{BlendMode, Color4f, Paint, PaintStyle, surfaces};

    let w = rect.width();
    let h = rect.height();
    if w <= 0.0 || h <= 0.0 || (params.radius <= 0.0 && params.spread <= 0.0) {
        return;
    }
    let sigma = params.radius * 0.57735; // Skia ConvertRadiusToSigma: BlurMaskFilter(radius) → sigma = radius/√3
    // Outset the blur input range (CropRect bounds = content ± pad) — same as the reference implementation's e×6
    let pad = params.radius * 2.0 + params.spread * 2.0;

    let w_px = w.ceil().max(1.0) as i32;
    let h_px = h.ceil().max(1.0) as i32;
    let alpha_bits = params.alpha.clamp(0.0, 1.0).to_bits();
    let key = ShadowMaskKey {
        w_px,
        h_px,
        shape_hash: shadow_shape_key(shape),
        spread_bits: params.spread.to_bits(),
        argb: [params.color.a, params.color.r, params.color.g, params.color.b],
        alpha_bits,
    };
    let image = if let Some(cached) = shadow_cache_get(&key) {
        cached
    } else {
        // 1. Offscreen (content size)
        let Some(mut surface) = surfaces::raster_n32_premul((w_px, h_px)) else {
            return;
        };
        #[cfg(feature = "fps")]
        crate::fps::note_raster_surface();
        let sc = surface.canvas();
        sc.clear(skia_safe::Color::TRANSPARENT);
        let local = Rect::new(0.0, 0.0, w, h);
        // 2. White shape
        let mut mask = Paint::default();
        mask.set_color(skia_safe::Color::WHITE);
        mask.set_anti_alias(true);
        draw_shadow_mask_shape(sc, local, shape, &mask);
        // spread: outer stroke (Fill + Stroke two passes — same as Compose createOuterShadowBitmap)
        if params.spread > 0.0 {
            let mut stroke = Paint::default();
            stroke.set_color(skia_safe::Color::WHITE);
            stroke.set_anti_alias(true);
            stroke.set_style(PaintStyle::Stroke);
            stroke.set_stroke_width(params.spread * 2.0);
            draw_shadow_mask_shape(sc, local, shape, &stroke);
        }
        // 3. SrcIn tinting (shadow color × shape alpha — transparent areas stay transparent)
        let a = params.color.a as f32 / 255.0 * params.alpha.clamp(0.0, 1.0);
        let mut tint = Paint::default();
        tint.set_color4f(
            Color4f::new(
                params.color.r as f32 / 255.0,
                params.color.g as f32 / 255.0,
                params.color.b as f32 / 255.0,
                a,
            ),
            None,
        );
        tint.set_blend_mode(BlendMode::SrcIn);
        sc.draw_paint(&tint);
        let snapshot = surface.image_snapshot();
        let bytes = (w_px as usize).saturating_mul(h_px as usize).saturating_mul(4);
        shadow_cache_insert(key, snapshot.clone(), bytes);
        snapshot
    };

    // 4. Main canvas: draw_image (absolute position, same as the reference implementation) + blur (applied at draw time)
    //    + CropRect bounds the blur input range (absolute coordinates — the same space as draw)
    let mut blur_paint = Paint::default();
    if sigma > 0.0 {
        let crop = skia_safe::image_filters::CropRect::from(Rect::from_xywh(
            rect.x() + params.offset_x - pad,
            rect.y() + params.offset_y - pad,
            w + pad * 2.0,
            h + pad * 2.0,
        ));
        blur_paint.set_image_filter(image_filters::blur(
            (sigma, sigma),
            skia_safe::TileMode::Clamp,
            None,
            crop,
        ));
    }
    canvas.draw_image(
        &image,
        (rect.x() + params.offset_x, rect.y() + params.offset_y),
        Some(&blur_paint),
    );
}

/// Render Background / Border / extract TextContent
pub(super) fn render_modifier_element<'a>(
    canvas: &Canvas,
    el: &'a ModifierElement,
    rect: Rect,
    last_background: &mut Option<(crate::graphics::Color, crate::graphics::Shape)>,
    morph_radii: Option<[(f32, f32); 4]>,
) -> Option<TextParams<'a>> {
    match el {
        ModifierElement::Background { color: bg, shape } => {
            // Evaluated ONCE per element per paint: the morph path, the fill and the border-merge
            // bookkeeping all see the same shape.
            let shape = shape.eval();
            let color = bg.eval();
            *last_background = Some((color, shape));
            match morph_radii {
                Some(r) => {
                    let mut paint = skia_safe::Paint::default();
                    paint.set_anti_alias(true);
                    let modulated = modulate_color(&color);
                    paint.set_color4f(Color4f::from(&modulated), None);
                    canvas.draw_rrect(
                        skia_safe::RRect::new_rect_radii(
                            rect,
                            &crate::transition::rrect_vectors(r),
                        ),
                        &paint,
                    );
                }
                None => draw_background(canvas, rect, &color, &shape),
            }
            None
        }
        ModifierElement::BackgroundBrush {
            brush: brush_spec,
            shape,
        } => {
            let shape = shape.eval();
            // Clear `last_background`: the brush replaces whatever solid fill came earlier, so a
            // later border must not collapse against that stale colour.
            *last_background = None;
            let brush = brush_spec.eval();
            match morph_radii {
                Some(r) => {
                    let Some(paint) = brush_paint(&brush, rect) else {
                        return None;
                    };
                    canvas.draw_rrect(
                        skia_safe::RRect::new_rect_radii(
                            rect,
                            &crate::transition::rrect_vectors(r),
                        ),
                        &paint,
                    );
                }
                None => draw_brush(canvas, rect, &brush, &shape),
            }
            None
        }
        ModifierElement::Border {
            width,
            color,
            shape,
        } => {
            let shape = shape.eval();
            let color = color.eval();
            // When the border's colour and shape both equal the container's, collapse it into the fill
            // (M3 `drawBox` semantics): stroking a translucent colour over that same fill blends it
            // twice, and the border reads visibly darker than the interior.
            if *last_background != Some((color, shape)) {
                // `rect`, not the node: the outline belongs to the container, which is smaller than the
                // node once `minimum_interactive_size` grew the node to the touch target.
                let (bx, by, bw, bh) = (rect.x(), rect.y(), rect.width(), rect.height());
                let w = width.to_logical_px();
                match morph_radii {
                    Some(r) => draw_border_morphed(canvas, bx, by, bw, bh, w, &color, r),
                    None => draw_border(canvas, bx, by, bw, bh, w, &color, &shape),
                }
            }
            None
        }
        ModifierElement::TextContent {
            content,
            font_size,
            color,
            font_weight,
            font_style,
            max_lines,
            align,
            overflow,
            soft_wrap,
            letter_spacing,
            line_height,
            ..
        } => Some(TextParams {
            content,
            font_size: *font_size,
            color,
            font_weight: *font_weight,
            font_style: *font_style,
            max_lines: *max_lines,
            align: *align,
            overflow: *overflow,
            soft_wrap: *soft_wrap,
            letter_spacing: *letter_spacing,
            line_height: *line_height,
        }),
        // DrawIcon is drawn by an explicit branch in the render_pass1 main loop (content-area rect — includes the padding offset)
        _ => None,
    }
}

/// Icon drawing: SVG path / SVG document / image file / variable-font symbol
pub(super) fn draw_icon(canvas: &Canvas, rect: Rect, direction: LayoutDirection, spec: &IconSpec) {
    let mirror = spec.auto_mirror && direction == LayoutDirection::Rtl;
    if mirror {
        canvas.save();
        let c = rect.center();
        canvas.translate((c.x, c.y));
        canvas.scale((-1.0, 1.0));
        canvas.translate((-c.x, -c.y));
    }
    // Evaluated once per paint: the bitmap filter, the SVG tint and the symbol colour all read the
    // same value, and a dynamic tint costs no recomposition.
    let tint = spec.tint.as_ref().map(|t| t.eval());
    match &spec.source {
        IconSource::SvgPath { .. }
        | IconSource::Svg(_)
        | IconSource::File(_)
        | IconSource::Asset(_) => {
            if let Some(decoded) = decoded_icon(&spec.source) {
                match decoded.as_ref() {
                    DecodedIcon::Bitmap {
                        image,
                        width,
                        height,
                    } => {
                        let dst = fit_rect(rect, *width, *height);
                        let src = Rect::new(0.0, 0.0, *width, *height);
                        let mut paint = Paint::default();
                        paint.set_anti_alias(true);
                        let m = current_modulate_alpha();
                        if m < 1.0 {
                            paint.set_alpha_f(m);
                        }
                        if let Some(tint) = tint
                            && let Some(filter) =
                                skia_safe::color_filters::blend(skia_color(tint), BlendMode::SrcIn)
                        {
                            paint.set_color_filter(filter);
                        }
                        // Bitmap scaling uses linear + linear mipmap (trilinear) with the Strict constraint:
                        // avoids aliasing when upscaling / moiré when downscaling (the default Fast + low-quality sampling)
                        canvas.draw_image_rect_with_sampling_options(
                            image,
                            Some((&src, skia_safe::canvas::SrcRectConstraint::Strict)),
                            dst,
                            SamplingOptions::new(FilterMode::Linear, MipmapMode::Linear),
                            &paint,
                        );
                    }
                    DecodedIcon::Svg { id, dom, width, height } => {
                        let cf = tint.map(|c| crate::graphics::ColorFilter::Tint {
                            color: c,
                            blend_mode: crate::graphics::BlendMode::SrcIn,
                        });
                        draw_svg_dom(
                            canvas,
                            *id,
                            dom,
                            fit_rect(rect, *width, *height),
                            cf.as_ref(),
                            modulate_alpha(1.0),
                        );
                    }
                }
            } else {
                // A failed decode used to paint nothing, which reads as a layout bug rather than a
                // missing file. Debug builds make it obvious; release stays quiet but keeps the
                // element's space so the layout still matches the design.
                #[cfg(debug_assertions)]
                draw_missing_image_placeholder(canvas, rect, &spec.source);
            }
        }
        #[cfg(any(
            feature = "material-symbols-outlined",
            feature = "material-symbols-rounded",
            feature = "material-symbols-sharp"
        ))]
        IconSource::Symbol(symbol) => {
            let size = rect.width().min(rect.height());
            if size > 0.0 {
                if let Some(blob) = crate::graphics::symbol_blob(*symbol, size, &spec.axes) {
                    let x = rect.left + (rect.width() - size) / 2.0;
                    let y = rect.top + (rect.height() - size) / 2.0 + size;
                    let mut paint = Paint::default();
                    paint.set_anti_alias(true);
                    let symbol_color = modulate_color(&tint.unwrap_or(crate::graphics::Color::BLACK));
                    paint.set_color(skia_color(symbol_color));
                    canvas.draw_text_blob(&blob, (x, y), &paint);
                }
            }
        }
    }
    if mirror {
        canvas.restore();
    }
}

/// Draw the stand-in for an image whose decode failed.
///
/// Debug only: a magenta box with a diagonal cross, the convention Compose and Flutter both use for a
/// missing bitmap. The point is that a missing file must never look like an empty layout, and it must
/// not spam the log either — each distinct source warns once per thread.
#[cfg(debug_assertions)]
fn draw_missing_image_placeholder(canvas: &Canvas, rect: Rect, source: &IconSource) {
    thread_local! {
        static WARNED: std::cell::RefCell<std::collections::HashSet<String>> =
            std::cell::RefCell::new(std::collections::HashSet::new());
    }
    let key = format!("{source:?}");
    let first = WARNED.with(|warned| warned.borrow_mut().insert(key));
    if first {
        log::warn!("[image] could not decode {source:?}; drawing the debug placeholder");
    }

    // Magenta fill at half alpha plus an opaque border: visible on a light and a dark surface without
    // depending on the theme, which is the whole reason it is not taken from the palette.
    let mut fill = Paint::default();
    fill.set_anti_alias(true);
    fill.set_color(skia_color(crate::graphics::Color::from_argb(
        0x80, 0xFF, 0x00, 0xFF,
    )));
    canvas.draw_rect(rect, &fill);

    let mut stroke = Paint::default();
    stroke.set_anti_alias(true);
    stroke.set_style(skia_safe::PaintStyle::Stroke);
    stroke.set_stroke_width(1.0);
    stroke.set_color(skia_color(crate::graphics::Color::from_argb(
        0xFF, 0xFF, 0x00, 0xFF,
    )));
    canvas.draw_rect(rect, &stroke);
    canvas.draw_line((rect.left, rect.top), (rect.right, rect.bottom), &stroke);
    canvas.draw_line((rect.right, rect.top), (rect.left, rect.bottom), &stroke);
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;

    /// The placeholder has to be a real magenta mark on the canvas, not merely "no crash": a blank
    /// image and a missing image would otherwise look identical, which is the bug this exists for.
    #[test]
    fn a_failed_decode_draws_a_magenta_placeholder() {
        let mut surface =
            skia_safe::Surface::new_raster_n32_premul((8, 8)).expect("raster surface");
        surface.canvas().clear(skia_safe::Color::TRANSPARENT);
        let rect = Rect::new(0.0, 0.0, 8.0, 8.0);
        let source = IconSource::file("definitely-not-a-real-file.png");
        draw_missing_image_placeholder(surface.canvas(), rect, &source);

        let image = surface.image_snapshot();
        let info = skia_safe::ImageInfo::new(
            (8, 8),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Unpremul,
            None,
        );
        let mut pixels = vec![0u8; 8 * 8 * 4];
        assert!(image.read_pixels(
            &info,
            &mut pixels,
            8 * 4,
            (0, 0),
            skia_safe::image::CachingHint::Allow
        ));

        // The centre pixel is inside the box and away from the cross.
        let centre = ((4 * 8) + 4) * 4;
        let (r, b) = (pixels[centre], pixels[centre + 2]);
        assert!(
            r > 100 && b > 100,
            "the placeholder should be magenta, got {r} and {b}"
        );
    }
}

/// winia `Color` → Skia color. Public because the `Canvas`/`DrawScope` API
/// (`crate::components::draw_scope`) draws through it too — one conversion for the whole crate rather than a
/// second copy inside the public drawing surface.
/// Maps winia BlendMode → skia BlendMode (the same 29 values)
pub(super) fn to_skia_blend_mode(bm: crate::graphics::BlendMode) -> BlendMode {
    use crate::graphics::BlendMode as BM;
    match bm {
        BM::Clear => BlendMode::Clear,
        BM::Src => BlendMode::Src,
        BM::Dst => BlendMode::Dst,
        BM::SrcOver => BlendMode::SrcOver,
        BM::DstOver => BlendMode::DstOver,
        BM::SrcIn => BlendMode::SrcIn,
        BM::DstIn => BlendMode::DstIn,
        BM::SrcOut => BlendMode::SrcOut,
        BM::DstOut => BlendMode::DstOut,
        BM::SrcATop => BlendMode::SrcATop,
        BM::DstATop => BlendMode::DstATop,
        BM::Xor => BlendMode::Xor,
        BM::Plus => BlendMode::Plus,
        BM::Modulate => BlendMode::Modulate,
        BM::Screen => BlendMode::Screen,
        BM::Overlay => BlendMode::Overlay,
        BM::Darken => BlendMode::Darken,
        BM::Lighten => BlendMode::Lighten,
        BM::ColorDodge => BlendMode::ColorDodge,
        BM::ColorBurn => BlendMode::ColorBurn,
        BM::HardLight => BlendMode::HardLight,
        BM::SoftLight => BlendMode::SoftLight,
        BM::Difference => BlendMode::Difference,
        BM::Exclusion => BlendMode::Exclusion,
        BM::Multiply => BlendMode::Multiply,
        BM::Hue => BlendMode::Hue,
        BM::Saturation => BlendMode::Saturation,
        BM::Color => BlendMode::Color,
        BM::Luminosity => BlendMode::Luminosity,
    }
}

/// Maps winia ColorFilter → skia ColorFilter (Tint/Matrix/Lighting)
pub(super) fn to_skia_color_filter(
    cf: &crate::graphics::ColorFilter,
) -> Option<skia_safe::ColorFilter> {
    use crate::graphics::ColorFilter as CF;
    match cf {
        CF::Tint { color, blend_mode } => {
            skia_safe::color_filters::blend(skia_color(*color), to_skia_blend_mode(*blend_mode))
        }
        CF::Matrix(m) => Some(skia_safe::color_filters::matrix_row_major(m, None)),
        CF::Lighting { multiply, add } => {
            skia_safe::color_filters::lighting(skia_color(*multiply), skia_color(*add))
        }
    }
}

/// FilterQuality → SamplingOptions (None/Low/Medium/High)
pub(super) fn sampling_options_for(q: crate::graphics::FilterQuality) -> SamplingOptions {
    use crate::graphics::FilterQuality as FQ;
    match q {
        FQ::None => SamplingOptions::new(FilterMode::Nearest, MipmapMode::None),
        FQ::Low => SamplingOptions::new(FilterMode::Linear, MipmapMode::None),
        FQ::Medium => SamplingOptions::new(FilterMode::Linear, MipmapMode::Nearest),
        FQ::High => SamplingOptions::new(FilterMode::Linear, MipmapMode::Linear),
    }
}

/// Image component drawing: ContentScale scaling + alignment + alpha + colorFilter + filterQuality
/// (content-area rect). Bitmap/SVG both go through content_scale_rect (full scaling/alignment/RTL),
/// and clipToBounds when exceeding the bounds (Crop/FillWidth/FillHeight cropping).
pub(super) fn draw_image_content(
    canvas: &Canvas,
    rect: Rect,
    source: &crate::graphics::IconSource,
    content_scale: crate::graphics::ContentScale,
    alignment: crate::graphics::ImageAlignment,
    alpha: f32,
    color_filter: Option<&crate::graphics::ColorFilter>,
    filter_quality: crate::graphics::FilterQuality,
    direction: crate::layout::LayoutDirection,
) {
    let Some(decoded) = crate::graphics::decoded_icon(source) else {
        return;
    };
    let rtl = direction == crate::layout::LayoutDirection::Rtl;
    match decoded.as_ref() {
        crate::graphics::DecodedIcon::Bitmap {
            image,
            width,
            height,
        } => {
            let dst = crate::graphics::content_scale_rect(
                content_scale,
                rect,
                *width,
                *height,
                alignment,
                rtl,
            );
            if dst.width() <= 0.0 || dst.height() <= 0.0 {
                return;
            }
            // Aligned with Compose Image's clipToBounds: when the content exceeds the bounds (Crop/FillWidth/
            // FillHeight uniform upscale), clip to the bounds; Fit/Inside never exceeds, so zero overhead
            let clipped = dst.left < rect.left
                || dst.top < rect.top
                || dst.right > rect.right
                || dst.bottom > rect.bottom;
            if clipped {
                canvas.save();
                canvas.clip_rect(rect, None, Some(false));
            }
            let src = Rect::new(0.0, 0.0, *width, *height);
            let mut paint = Paint::default();
            paint.set_anti_alias(true);
            paint.set_alpha_f(modulate_alpha(alpha));
            if let Some(cf) = color_filter
                && let Some(filter) = to_skia_color_filter(cf)
            {
                paint.set_color_filter(filter);
            }
            canvas.draw_image_rect_with_sampling_options(
                image,
                Some((&src, skia_safe::canvas::SrcRectConstraint::Strict)),
                dst,
                sampling_options_for(filter_quality),
                &paint,
            );
            if clipped {
                canvas.restore();
            }
        }
        crate::graphics::DecodedIcon::Svg { id, dom, width, height } => {
            // Same source of truth as the bitmap: content_scale_rect full scaling/alignment + clipToBounds
            let dst = crate::graphics::content_scale_rect(
                content_scale,
                rect,
                *width,
                *height,
                alignment,
                rtl,
            );
            if dst.width() <= 0.0 || dst.height() <= 0.0 {
                return;
            }
            let clipped = dst.left < rect.left
                || dst.top < rect.top
                || dst.right > rect.right
                || dst.bottom > rect.bottom;
            if clipped {
                canvas.save();
                canvas.clip_rect(rect, None, Some(false));
            }
            draw_svg_dom(canvas, *id, dom, dst, color_filter, modulate_alpha(alpha));
            if clipped {
                canvas.restore();
            }
        }
    }
}

/// Uniformly scale and center (ContentScale.Fit semantics)
pub(super) fn fit_rect(rect: Rect, iw: f32, ih: f32) -> Rect {
    if iw <= 0.0 || ih <= 0.0 {
        return rect;
    }
    let scale = (rect.width() / iw).min(rect.height() / ih);
    let w = iw * scale;
    let h = ih * scale;
    Rect::from_xywh(
        rect.left + (rect.width() - w) / 2.0,
        rect.top + (rect.height() - h) / 2.0,
        w,
        h,
    )
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum ColorFilterKey {
    Tint { argb: [u8; 4], blend_mode: u8 },
    Matrix([u32; 20]),
    Lighting { multiply: [u8; 4], add: [u8; 4] },
}

impl ColorFilterKey {
    fn from_filter(cf: &crate::graphics::ColorFilter) -> Self {
        match cf {
            crate::graphics::ColorFilter::Tint { color, blend_mode } => Self::Tint {
                argb: [color.a, color.r, color.g, color.b],
                blend_mode: *blend_mode as u8,
            },
            crate::graphics::ColorFilter::Matrix(m) => {
                let mut bits = [0u32; 20];
                for (dst, &v) in bits.iter_mut().zip(m.iter()) {
                    *dst = if v == 0.0 { 0.0f32.to_bits() } else { v.to_bits() };
                }
                Self::Matrix(bits)
            }
            crate::graphics::ColorFilter::Lighting { multiply, add } => Self::Lighting {
                multiply: [multiply.a, multiply.r, multiply.g, multiply.b],
                add: [add.a, add.r, add.g, add.b],
            },
        }
    }
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct TintedSvgKey {
    svg_id: u64,
    w_px: i32,
    h_px: i32,
    filter: Option<ColorFilterKey>,
}

#[derive(Default)]
struct TintedSvgCache {
    map: std::collections::HashMap<TintedSvgKey, (skia_safe::Image, usize)>,
    order: std::collections::VecDeque<TintedSvgKey>,
    bytes: usize,
}

const MAX_TINTED_SVGS: usize = 128;
const MAX_TINTED_SVG_BYTES: usize = 4 * 1024 * 1024;
const MAX_TINTED_SVG_DIM: i32 = 256;

thread_local! {
    static TINTED_SVG_CACHE: std::cell::RefCell<TintedSvgCache> =
        std::cell::RefCell::new(TintedSvgCache::default());
}

#[cfg(test)]
pub(super) static TINTED_SVG_CACHE_HITS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
pub(super) static TINTED_SVG_CACHE_MISSES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
pub(super) static TINTED_SVG_SAVE_LAYER_FALLBACKS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub(super) fn reset_tinted_svg_cache_for_test() {
    TINTED_SVG_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        cache.map.clear();
        cache.order.clear();
        cache.bytes = 0;
    });
}

#[cfg(test)]
pub(super) fn tinted_svg_cache_len() -> usize {
    TINTED_SVG_CACHE.with(|cell| cell.borrow().map.len())
}

fn tinted_svg_cache_get(key: &TintedSvgKey) -> Option<skia_safe::Image> {
    TINTED_SVG_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        let img = cache.map.get(key).map(|(img, _)| img.clone())?;
        if let Some(pos) = cache.order.iter().position(|k| k == key) {
            cache.order.remove(pos);
            cache.order.push_back(*key);
        }
        Some(img)
    })
}

fn tinted_svg_cache_insert(key: TintedSvgKey, img: skia_safe::Image, bytes: usize) {
    TINTED_SVG_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some((_, old_bytes)) = cache.map.remove(&key) {
            cache.bytes = cache.bytes.saturating_sub(old_bytes);
            if let Some(pos) = cache.order.iter().position(|k| k == &key) {
                cache.order.remove(pos);
            }
        }
        cache.bytes = cache.bytes.saturating_add(bytes);
        cache.map.insert(key, (img, bytes));
        cache.order.push_back(key);
        while cache.map.len() > MAX_TINTED_SVGS || cache.bytes > MAX_TINTED_SVG_BYTES {
            let Some(oldest) = cache.order.pop_front() else {
                break;
            };
            if cache.map.len() == 1 {
                break;
            }
            if let Some((_, old_bytes)) = cache.map.remove(&oldest) {
                cache.bytes = cache.bytes.saturating_sub(old_bytes);
            }
        }
    })
}

/// Returns device pixel dimensions when the current canvas transform is a pure positive
/// scale+translate and the resulting bitmap fits within the tinted SVG cache bound.
fn cached_svg_pixel_size(canvas: &Canvas, dst: Rect) -> Option<(i32, i32)> {
    let m = canvas.local_to_device_as_3x3();
    if m.has_perspective() {
        return None;
    }
    let sx = m.scale_x();
    let sy = m.scale_y();
    if m.skew_x().abs() > 1e-4 || m.skew_y().abs() > 1e-4 || sx <= 1e-4 || sy <= 1e-4 {
        return None;
    }
    let raw_w = dst.width() * sx;
    let raw_h = dst.height() * sy;
    if !raw_w.is_finite() || !raw_h.is_finite() || raw_w <= 0.0 || raw_h <= 0.0 {
        return None;
    }
    let w_px = raw_w.round().max(1.0) as i32;
    let h_px = raw_h.round().max(1.0) as i32;
    if w_px > MAX_TINTED_SVG_DIM || h_px > MAX_TINTED_SVG_DIM {
        return None;
    }
    Some((w_px, h_px))
}

pub(super) fn draw_svg_dom_uncached(
    canvas: &Canvas,
    dom: &RefCell<svg::Dom>,
    dst: Rect,
    color_filter: Option<&crate::graphics::ColorFilter>,
    alpha: f32,
) {
    canvas.save();
    canvas.translate((dst.left, dst.top));
    let need_layer = color_filter.is_some() || alpha < 1.0;
    let layer = if need_layer {
        let mut paint = Paint::default();
        if let Some(cf) = color_filter
            && let Some(filter) = to_skia_color_filter(cf)
        {
            paint.set_color_filter(filter);
        }
        if alpha < 1.0 {
            paint.set_alpha_f(alpha.clamp(0.0, 1.0));
        }
        let local_bounds = Rect::from_xywh(0.0, 0.0, dst.width(), dst.height());
        #[cfg(feature = "fps")]
        crate::fps::note_save_layer(Some(local_bounds));
        Some(
            canvas.save_layer(
                &skia_safe::canvas::SaveLayerRec::default()
                    .bounds(&local_bounds)
                    .paint(&paint),
            ),
        )
    } else {
        None
    };
    // Cached thread-locally; set_container_size during drawing is not cross-thread
    dom.borrow_mut()
        .set_container_size((dst.width(), dst.height()));
    dom.borrow().render(canvas);
    if layer.is_some() {
        canvas.restore();
    }
    canvas.restore();
}

pub(super) fn draw_svg_dom(
    canvas: &Canvas,
    svg_id: u64,
    dom: &RefCell<svg::Dom>,
    dst: Rect,
    color_filter: Option<&crate::graphics::ColorFilter>,
    alpha: f32,
) {
    if dst.width() <= 0.0 || dst.height() <= 0.0 {
        return;
    }
    // Skip degenerate zero-scale SVG draws before creating an offscreen save_layer.
    {
        let m = canvas.local_to_device_as_3x3();
        let x_degenerate = m.scale_x().abs() <= 1e-4 && m.skew_x().abs() <= 1e-4;
        let y_degenerate = m.scale_y().abs() <= 1e-4 && m.skew_y().abs() <= 1e-4;
        if !m.has_perspective() && (x_degenerate || y_degenerate) {
            return;
        }
    }
    let need_layer = color_filter.is_some() || alpha < 1.0;
    // Cache tinted or translucent small SVGs at device pixel size to avoid per-frame save_layer.
    // Alpha stays on the outer draw paint so fades reuse a single cached raster entry.
    if need_layer {
        if let Some((w_px, h_px)) = cached_svg_pixel_size(canvas, dst) {
            let resolved_filter = color_filter.and_then(|cf| {
                to_skia_color_filter(cf).map(|sk_filter| (ColorFilterKey::from_filter(cf), sk_filter))
            });
            let key = TintedSvgKey {
                svg_id,
                w_px,
                h_px,
                filter: resolved_filter.as_ref().map(|(k, _)| *k),
            };
            let image = if let Some(cached) = tinted_svg_cache_get(&key) {
                #[cfg(test)]
                TINTED_SVG_CACHE_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Some(cached)
            } else if let Some(mut surface) = skia_safe::surfaces::raster_n32_premul((w_px, h_px)) {
                #[cfg(test)]
                TINTED_SVG_CACHE_MISSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                #[cfg(feature = "fps")]
                crate::fps::note_raster_surface();
                let sc = surface.canvas();
                sc.clear(skia_safe::Color::TRANSPARENT);
                sc.scale((w_px as f32 / dst.width(), h_px as f32 / dst.height()));
                let local_bounds = Rect::from_xywh(0.0, 0.0, dst.width(), dst.height());
                let layer = resolved_filter.map(|(_, sk_filter)| {
                    let mut lp = Paint::default();
                    lp.set_color_filter(sk_filter);
                    sc.save_layer(
                        &skia_safe::canvas::SaveLayerRec::default()
                            .bounds(&local_bounds)
                            .paint(&lp),
                    )
                });
                dom.borrow_mut()
                    .set_container_size((dst.width(), dst.height()));
                dom.borrow().render(sc);
                if layer.is_some() {
                    sc.restore();
                }
                let snapshot = surface.image_snapshot();
                let bytes = (w_px as usize).saturating_mul(h_px as usize).saturating_mul(4);
                tinted_svg_cache_insert(key, snapshot.clone(), bytes);
                Some(snapshot)
            } else {
                None
            };
            if let Some(image) = image {
                let mut paint = Paint::default();
                paint.set_anti_alias(true);
                if alpha < 1.0 {
                    paint.set_alpha_f(alpha.clamp(0.0, 1.0));
                }
                canvas.draw_image_rect_with_sampling_options(
                    &image,
                    None,
                    dst,
                    SamplingOptions::new(FilterMode::Linear, MipmapMode::None),
                    &paint,
                );
                return;
            }
        }
        #[cfg(test)]
        TINTED_SVG_SAVE_LAYER_FALLBACKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    draw_svg_dom_uncached(canvas, dom, dst, color_filter, alpha);
}
