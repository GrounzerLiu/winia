use super::*;

// ── Backdrop blur (BackdropBlur) ──

/// Backdrop blur sampling region: blur sigma = radius (3σ sampling range); the snapshot expansion must cover
/// 3σ so it does not touch the snapshot boundary (Clamp repeats pixels and creates edge streaks).
const BACKDROP_BLUR_MARGIN: f32 = 3.0;

/// Node backdrop blur — based on the v1 `item.rs` implementation. Key points:
/// 1. **Physical-pixel snapshot**: map the node's four corners through the current canvas matrix (including the global HiDPI scale,
///    ancestor scroll/overlay translations) to screen physical coordinates, take the AABB expanded by margin,
///    and clamp to the surface bounds (when crossing the top/left edge, anchor at the intersection origin to prevent content offset;
///    using bare logical coordinates ×sf alone misaligns inside scrolling containers/overlays)
/// 2. **CropRect limits the filter output** to the snapshot size (prevents the filter from processing out-of-bounds regions)
/// 3. **clip to the node rect**: show only the node interior; the margin band is excluded from composition (no white haze bleeding out)
/// 4. **draw_image draws it back**: the inverse matrix maps the snapshot origin (physical pixels) back to canvas logical coordinates,
///    scale(1/matrix scale) — snapshot pixels and physical pixels are strictly 1:1, no sampling rescale,
///    so edges do not flicker while moving
/// Semantics: runs **before** the node's own content (background/text/children) is drawn — the snapshot
/// contains only already-drawn content "beneath it" (ancestors + earlier siblings), matching Compose.
/// Known limitations (same as v1): the blur is drawn before graphicsLayer transforms/alpha —
/// the node's own alpha/scale/rotation does not affect the blur layer; under a rotated ancestor, draw-back is only
/// translate+scale, an approximation. These cases are not covered by the demo.
pub(super) fn draw_backdrop_blur(canvas: &Canvas, x: f32, y: f32, w: f32, h: f32, radius: f32) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let margin = radius * BACKDROP_BLUR_MARGIN;

    // Node screen physical position: mapped by the current canvas matrix (including global sf and ancestor scroll/gl/overlay)
    let m = canvas.local_to_device_as_3x3();
    let corners = [
        m.map_point((x, y)),
        m.map_point((x + w, y)),
        m.map_point((x, y + h)),
        m.map_point((x + w, y + h)),
    ];
    let (sx0, sy0) = corners.iter().fold((f32::MAX, f32::MAX), |acc, p| {
        (acc.0.min(p.x), acc.1.min(p.y))
    });
    let (sx1, sy1) = corners.iter().fold((f32::MIN, f32::MIN), |acc, p| {
        (acc.0.max(p.x), acc.1.max(p.y))
    });
    if !sx1.is_finite() || !sy1.is_finite() {
        return;
    }
    // Physical-pixel bounds (floor/ceil — truncation would drop edge pixels), clamped to the surface:
    // `image_snapshot_with_bounds` intersects with the surface — if the node (or its 3σ
    // sampling region) crosses the top/left edge, the returned image is anchored at the intersection origin (0,0); drawing back
    // anchored at the un-clamped (left,top) offsets the whole image by (-left,-top) physical pixels (regression:
    // the old two-phase implementation had `.max(0.0)`). After clamping, anchor at the clamped origin and it aligns.
    let Some(surface) = (unsafe { canvas.surface() }) else {
        return;
    };
    let (sw_s, sh_s) = (surface.width(), surface.height());
    let Some(bounds) = backdrop_snapshot_irect(sx0, sy0, sx1, sy1, margin, sw_s, sh_s) else {
        return;
    };
    let (left, top, right, bottom) = (bounds.left, bounds.top, bounds.right, bounds.bottom);

    let Some(snap) = surface_snapshot(canvas, IRect::from_ltrb(left, top, right, bottom)) else {
        return;
    };
    let (sw, sh) = {
        let info = snap.image_info();
        (info.width(), info.height())
    };
    if sw <= 0 || sh <= 0 {
        return;
    }

    // CropRect limits the blur output to the snapshot extent (per v1: prevents the filter from sampling out-of-bounds regions)
    let mut paint = Paint::default();
    paint.set_image_filter(image_filters::blur(
        (radius, radius),
        skia_safe::TileMode::Clamp,
        None,
        image_filters::CropRect::from(Rect::from_wh(sw as f32, sh as f32)),
    ));

    // Draw back: snapshot origin physical (left,top) → canvas logical coordinates (inverse matrix)
    let Some(inv) = m.invert() else { return };
    let origin = inv.map_point((left as f32, top as f32));
    // Matrix scale (use the diagonal directly when there is no rotation/skew; otherwise uniform scale = 1/√|det| as an approximation)
    let (rc00, rc01, rc10, rc11) = (m.rc(0, 0), m.rc(0, 1), m.rc(1, 0), m.rc(1, 1));
    let det = rc00 * rc11 - rc01 * rc10;
    if !det.is_finite() || det.abs() < 1e-9 {
        return;
    }
    let (sc_x, sc_y) =
        if rc01.abs() < 1e-4 && rc10.abs() < 1e-4 && rc00.abs() > 1e-4 && rc11.abs() > 1e-4 {
            (1.0 / rc00, 1.0 / rc11)
        } else {
            let s = 1.0 / det.abs().sqrt();
            (s, s)
        };

    canvas.save();
    // clip to the node rect (logical coordinates — transformed automatically by the canvas matrix)
    canvas.clip_rect(Rect::from_xywh(x, y, w, h), None, None);
    canvas.translate((origin.x, origin.y));
    canvas.scale((sc_x, sc_y));
    canvas.draw_image(&snap, skia_safe::Point::new(0.0, 0.0), Some(&paint));
    canvas.restore();
}

/// Snapshot physical-pixel bounds: AABB expanded by margin, rounded with floor/ceil, then clamped to
/// the surface extent. Returns None when there is no intersection with the surface (no blur needed).
pub(super) fn backdrop_snapshot_irect(
    sx0: f32,
    sy0: f32,
    sx1: f32,
    sy1: f32,
    margin: f32,
    sw_s: i32,
    sh_s: i32,
) -> Option<IRect> {
    let left = ((sx0 - margin).floor() as i32).clamp(0, sw_s);
    let top = ((sy0 - margin).floor() as i32).clamp(0, sh_s);
    let right = ((sx1 + margin).ceil() as i32).clamp(0, sw_s);
    let bottom = ((sy1 + margin).ceil() as i32).clamp(0, sh_s);
    if right <= left || bottom <= top {
        None
    } else {
        Some(IRect::from_ltrb(left, top, right, bottom))
    }
}

pub(super) fn surface_snapshot(
    canvas: &Canvas,
    bounds: skia_safe::IRect,
) -> Option<skia_safe::Image> {
    let surface = unsafe { canvas.surface() }?;
    let mut surface = surface.clone();
    surface.image_snapshot_with_bounds(bounds)
}
