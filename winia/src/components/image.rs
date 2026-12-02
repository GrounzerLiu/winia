//! Image 组件 — 对齐 Compose foundation `Image`
//!
//! 布局按图片固有尺寸（位图像素尺寸 / SVG viewBox），`Modifier` 可覆盖
//! （size / fillMaxWidth 等——与 Compose 语义一致：未指定维度以固有尺寸为基准）。
//! 绘制支持 `ContentScale`（Fit 默认）缩放 + 9 向对齐 + alpha；
//! 来源复用 `IconSource`（文件位图 png/jpg/webp/bmp + SVG 文档，统一解码缓存）。
//!
//! Accessibility: `contentDescription` publishes an `Image` semantics node; an image without one stays
//! out of the tree entirely, which is Compose's decorative case.
//!
//! Both sources scale through the same `content_scale_rect` — scaling, alignment and RTL, then
//! clipToBounds — so an SVG and a bitmap behave identically.

use crate::composable;
use crate::graphics::IconSource;
use crate::graphics::{ColorFilter, FilterQuality};
use crate::graphics::{ContentScale, ImageAlignment};
use crate::modifier::Modifier;
use crate::runtime::composer::ComposeCtx;

impl Default for ContentScale {
    fn default() -> Self {
        Self::Fit
    }
}

impl ContentScale {
    /// The `(sx, sy)` this mode applies from a content size to a bounds size — the single
    /// source of truth for the scaling maths. `content_scale_rect` (Image) and the
    /// shared-element flight path both go through it.
    pub(crate) fn scale_factors(self, content: (f32, f32), bounds: (f32, f32)) -> (f32, f32) {
        let ((cw, ch), (bw, bh)) = (content, bounds);
        if cw <= 0.0 || ch <= 0.0 || bw <= 0.0 || bh <= 0.0 {
            return (1.0, 1.0);
        }
        let (rx, ry) = (bw / cw, bh / ch);
        match self {
            ContentScale::None => (1.0, 1.0),
            ContentScale::FillBounds => (rx, ry),
            ContentScale::FillWidth => (rx, rx),
            ContentScale::FillHeight => (ry, ry),
            ContentScale::Fit => (rx.min(ry), rx.min(ry)),
            ContentScale::Crop => (rx.max(ry), rx.max(ry)),
            ContentScale::Inside => {
                let s = rx.min(ry).min(1.0);
                (s, s)
            }
        }
    }

    /// Top-left offset of the scaled content inside the bounds, from the alignment.
    pub(crate) fn align_offset(
        alignment: ImageAlignment,
        scaled: (f32, f32),
        bounds: (f32, f32),
        rtl: bool,
    ) -> (f32, f32) {
        let ((sw, sh), (bw, bh)) = (scaled, bounds);
        let fx = match alignment {
            ImageAlignment::TopStart
            | ImageAlignment::CenterStart
            | ImageAlignment::BottomStart => {
                if rtl {
                    1.0
                } else {
                    0.0
                }
            }
            ImageAlignment::TopCenter | ImageAlignment::Center | ImageAlignment::BottomCenter => {
                0.5
            }
            _ => {
                if rtl {
                    0.0
                } else {
                    1.0
                }
            }
        };
        let fy = match alignment {
            ImageAlignment::TopStart | ImageAlignment::TopCenter | ImageAlignment::TopEnd => 0.0,
            ImageAlignment::CenterStart | ImageAlignment::Center | ImageAlignment::CenterEnd => 0.5,
            _ => 1.0,
        };
        ((bw - sw) * fx, (bh - sh) * fy)
    }
}

impl Default for ImageAlignment {
    fn default() -> Self {
        Self::Center
    }
}

/// 图片组件（对标 Compose foundation `Image`）。
///
/// ```ignore
/// Image::file("assets/sample.png")
///     .modifier(Modifier::new().width(200.0))
///     .content_scale(ContentScale::Crop)
///     .build(ctx);
/// ```
pub struct Image {
    source: IconSource,
    /// The unresolved resource name, when this image came from [`crate::res::image`]. `build` replaces
    /// `source` with the file the current configuration selects, so everything below this component —
    /// the decode cache, the painter, the intrinsic size — only ever sees a concrete path.
    resource: Option<std::sync::Arc<str>>,
    modifier: Modifier,
    alignment: ImageAlignment,
    content_scale: ContentScale,
    alpha: crate::graphics::Dyn<f32>,
    color_filter: Option<crate::graphics::Dyn<ColorFilter>>,
    filter_quality: FilterQuality,
    /// The accessible description. `build` publishes it as an `Image` semantics node; an image without one
    /// stays out of the tree entirely, which is Compose's decorative case.
    content_description: Option<String>,
}

impl Image {
    /// 从图标源创建（位图文件 / SVG 文档——复用 IconSource 解码缓存）
    pub fn new(source: IconSource) -> Self {
        Image {
            source,
            resource: None,
            modifier: Modifier::new(),
            alignment: ImageAlignment::Center,
            content_scale: ContentScale::Fit,
            alpha: crate::graphics::Dyn::Static(1.0),
            color_filter: None,
            filter_quality: FilterQuality::Low,
            content_description: None,
        }
    }

    /// 从图片文件创建（png/jpg/jpeg/webp/bmp/svg，按扩展名解码）
    pub fn file(path: impl Into<std::sync::Arc<str>>) -> Self {
        Self::new(IconSource::file(path))
    }

    /// 从 SVG 文档字符串创建
    pub fn svg(data: impl Into<std::sync::Arc<str>>) -> Self {
        Self::new(IconSource::svg(data))
    }

    /// An image from an exact asset path — no qualifier resolution.
    ///
    /// This is the Asset half of the split in `docs/resources.md`: the path is used as given. For a
    /// name that the configuration resolves, use [`crate::res::image`].
    pub fn from_path(path: impl Into<std::sync::Arc<str>>) -> Self {
        Self::new(IconSource::asset(path))
    }

    /// An image from a resource name; [`crate::res::image`] is the public entry point.
    pub(crate) fn from_resource(name: impl Into<std::sync::Arc<str>>) -> Self {
        let name: std::sync::Arc<str> = name.into();
        let mut image = Self::new(IconSource::Asset(name.clone()));
        image.resource = Some(name);
        image
    }

    /// 修饰符链（尺寸/裁剪等——覆盖固有尺寸布局）
    pub fn modifier(mut self, modifier: Modifier) -> Self {
        self.modifier = self.modifier.then(modifier);
        self
    }

    /// 内容对齐（默认 Center——对标 Compose `alignment`）
    pub fn alignment(mut self, alignment: ImageAlignment) -> Self {
        self.alignment = alignment;
        self
    }

    /// 缩放模式（默认 Fit——对标 Compose `contentScale`）
    pub fn content_scale(mut self, scale: ContentScale) -> Self {
        self.content_scale = scale;
        self
    }

    /// 整体透明度（默认 1.0——对标 Compose `alpha`）
    pub fn alpha(mut self, alpha: impl Into<crate::graphics::Dyn<f32>>) -> Self {
        self.alpha = alpha.into();
        self
    }

    /// 颜色滤镜（默认无——对标 Compose `colorFilter`：Tint 染色/
    /// Matrix 矩阵/Lighting 光照）
    pub fn color_filter(mut self, filter: impl Into<crate::graphics::Dyn<ColorFilter>>) -> Self {
        self.color_filter = Some(filter.into());
        self
    }

    /// 位图采样质量（默认 Low 双线性——对标 Compose `filterQuality`）
    pub fn filter_quality(mut self, quality: FilterQuality) -> Self {
        self.filter_quality = quality;
        self
    }

    /// The accessible description. `build` publishes it as an `Image` semantics node, so this is what a
    /// screen reader announces; an image without one stays out of the tree.
    pub fn content_description(mut self, desc: impl Into<String>) -> Self {
        self.content_description = Some(desc.into());
        self
    }

    /// 构建图片节点（叶子——布局按固有尺寸，绘制经 ImageContent modifier）
    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx) {
        // 参数暂存（source 变化 → 重测；content_scale/alignment/alpha/color_filter/
        // filter_quality 仅影响绘制——渲染每帧全量执行，无需声明 changed）
        // Resolve before anything reads the source: from here on this is an ordinary asset path, so the
        // decode cache, the painter and the intrinsic size need no notion of qualifiers.
        let mut source = self.source.clone();
        if let Some(name) = &self.resource {
            // Reading the configuration is the subscription: a locale or dark switch re-runs build,
            // which resolves a different path and therefore loads a different file.
            let configuration = crate::res::configuration(ctx);
            source = IconSource::Asset(std::sync::Arc::from(crate::res::resource_path_for(
                crate::res::ResourceKind::Images,
                name,
                &configuration,
            )));
        }
        ctx.changed(&source);
        let key = ctx.next_key();
        // A described image is an image with a name; an undescribed one is decorative and stays out
        // of the semantics tree (the parameter used to be inert — see docs/semantics.md).
        let mut base = self.modifier;
        if let Some(description) = self.content_description.as_deref() {
            base = base.semantics(
                crate::semantics::SemanticsConfig::new()
                    .role(crate::semantics::SemanticsRole::Image)
                    .content_description(description),
            );
        }
        let modifier = base.image_content(
            source,
            self.content_scale,
            self.alignment,
            self.alpha,
            self.color_filter,
            self.filter_quality,
        );
        ctx.start_leaf(key, modifier);
        ctx.end_node();
    }

    // ── Getters（测试用）──
    pub fn get_source(&self) -> &IconSource {
        &self.source
    }
    pub fn get_content_scale(&self) -> ContentScale {
        self.content_scale
    }
    pub fn get_alignment(&self) -> ImageAlignment {
        self.alignment
    }
    pub fn get_alpha(&self) -> f32 {
        self.alpha.eval()
    }
    pub fn get_color_filter(&self) -> Option<ColorFilter> {
        self.color_filter.as_ref().map(|filter| filter.eval())
    }
    pub fn get_filter_quality(&self) -> FilterQuality {
        self.filter_quality
    }
    pub fn get_modifier(&self) -> &Modifier {
        &self.modifier
    }
}

// ═══════════════════════════════════════════════════════════
// 测试
// ═══════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_image_builder_defaults() {
        let img = Image::file("assets/sample.png");
        assert_eq!(img.get_content_scale(), ContentScale::Fit);
        assert_eq!(img.get_alignment(), ImageAlignment::Center);
        assert_eq!(img.get_alpha(), 1.0);
        assert_eq!(img.get_color_filter(), None, "默认无滤镜");
        assert_eq!(img.get_filter_quality(), FilterQuality::Low, "默认双线性");
        assert!(matches!(img.get_source(), IconSource::File(_)));
        let img2 = Image::svg("<svg viewBox=\"0 0 24 24\"/>");
        assert!(matches!(img2.get_source(), IconSource::Svg(_)));
    }
    #[test]
    fn test_image_builder_color_filter_and_quality() {
        use crate::graphics::{BlendMode, Color};
        let img = Image::file("a.png")
            .color_filter(ColorFilter::Tint {
                color: Color::RED,
                blend_mode: BlendMode::SrcIn,
            })
            .filter_quality(FilterQuality::High);
        assert!(matches!(
            img.get_color_filter(),
            Some(ColorFilter::Tint { color, blend_mode }) if color == Color::RED && blend_mode == BlendMode::SrcIn
        ));
        assert_eq!(img.get_filter_quality(), FilterQuality::High);

        let gray = ColorFilter::Matrix([
            0.2126, 0.7152, 0.0722, 0.0, 0.0, 0.2126, 0.7152, 0.0722, 0.0, 0.0, 0.2126, 0.7152,
            0.0722, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0,
        ]);
        let img2 = Image::file("a.png").color_filter(gray.clone());
        assert_eq!(img2.get_color_filter(), Some(gray.clone()));
        assert_ne!(
            img.get_color_filter(),
            Some(gray),
            "Tint 与 Matrix 是不同滤镜"
        );
    }

    #[test]
    fn test_image_modifier_appends_rather_than_replaces() {
        // A second `.modifier()` has to ADD to the chain, as `Icon` and `IconToggleButton` do. A replacing
        // setter silently drops the first one; the two different axes below make that observable through
        // `resolved_size`.
        let img = Image::file("a.png")
            .modifier(Modifier::new().width(100.0))
            .modifier(Modifier::new().height(50.0));
        assert_eq!(
            img.get_modifier().resolved_size(),
            Some((Some(100.0), Some(50.0))),
            "both calls contribute — a replacing setter would leave only the height"
        );
    }
}
