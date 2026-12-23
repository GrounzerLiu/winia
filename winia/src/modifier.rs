//! Modifier system — immutable chained modifiers + custom extensions
//!
//! Similar to Jetpack Compose's Modifier, used to decouple appearance/behavior/layout.
//! - Chained API: `Modifier::new().size(100, 100).padding(10).background(Color::RED)`
//! - Left to right = outside to inside
//! - Three categories: LayoutModifier / DrawModifier / PointerInputModifier

#[cfg(test)]
use crate::fling::SnapInfo;
use crate::graphics::{
    BackgroundColor, Color, ColorFilter, FilterQuality, GraphicsLayerParams, GraphicsLayerSpec,
    ShadowParams, Shape, TransformOrigin,
};
use crate::graphics::{DEFAULT_AMBIENT_SHADOW_COLOR, DEFAULT_SPOT_SHADOW_COLOR};
use crate::input::interaction::MutableInteractionSource;
use crate::input::{KbEvent, PointerEvent};
use crate::layout::{Dimension, IntrinsicSize, SizeValue};
use crate::text::RichSpanStyle;
use std::fmt::{self, Debug};
use std::ops::Range;
use std::sync::Arc;

// ── Dimension ──

// ── Shape ──

// ── Color (placeholder) ──

// ── Modifier ──

// ── KbEvent ──

// ── PointerEvent ──

// ── Image drawing types (ColorFilter / FilterQuality / BlendMode — aligned with Compose ui.graphics) ──

// ── Modifier ──

/// The immutable Modifier chain.
///
/// Each modifier method call returns a new Modifier (internally `elements` appends in a clone-on-write fashion).
/// Clone is a cheap operation.
pub(crate) const PAINT_FLAG_SHADOW: u32 = 1 << 0;
pub(crate) const PAINT_FLAG_INNER_SHADOW: u32 = 1 << 1;
pub(crate) const PAINT_FLAG_RIPPLE: u32 = 1 << 2;
pub(crate) const PAINT_FLAG_CLIP: u32 = 1 << 3;
pub(crate) const PAINT_FLAG_SCROLL: u32 = 1 << 4;
pub(crate) const PAINT_FLAG_GRAPHICS_LAYER: u32 = 1 << 5;
pub(crate) const PAINT_FLAG_BLUR: u32 = 1 << 6;
pub(crate) const PAINT_FLAG_SIZE_OR_FILL: u32 = 1 << 7;
pub(crate) const PAINT_FLAG_TEXT_VISIBLE: u32 = 1 << 8;
pub(crate) const PAINT_FLAG_DRAW: u32 = 1 << 9;
pub(crate) const PAINT_FLAG_BACKDROP_BLUR: u32 = 1 << 10;
pub(crate) const PAINT_FLAG_MAIN_PASS: u32 = 1 << 11;
pub(crate) const PAINT_FLAG_TEXT_FIELD: u32 = 1 << 12;
pub(crate) const PAINT_FLAG_NO_FOCUS_RING: u32 = 1 << 13;
pub(crate) const PAINT_FLAG_FOCUSABLE: u32 = 1 << 14;
pub(crate) const PAINT_FLAG_CUSTOM_DRAW: u32 = 1 << 15;
pub(crate) const PAINT_FLAG_HAS_VISIBLE: u32 = 1 << 16;
pub(crate) const PAINT_FLAG_ITEM_HOST: u32 = 1 << 17;
pub(crate) const PAINT_FLAG_CLIP_SCROLLABLE: u32 = 1 << 18;
pub(crate) const PAINT_FLAG_TEXT_PAINT: u32 = 1 << 19;

fn element_paint_flags(el: &ModifierElement) -> u32 {
    match el {
        ModifierElement::Shadow { clip, .. } => {
            PAINT_FLAG_SHADOW | if *clip { PAINT_FLAG_CLIP | PAINT_FLAG_MAIN_PASS } else { 0 }
        }
        ModifierElement::InnerShadow { .. } => PAINT_FLAG_INNER_SHADOW,
        ModifierElement::Ripple { .. } => PAINT_FLAG_RIPPLE,
        ModifierElement::Clip { .. } => PAINT_FLAG_CLIP | PAINT_FLAG_MAIN_PASS,
        ModifierElement::VerticalScroll { .. } | ModifierElement::HorizontalScroll { .. } => {
            PAINT_FLAG_SCROLL | PAINT_FLAG_CLIP | PAINT_FLAG_MAIN_PASS
        }
        ModifierElement::GraphicsLayer { .. } => PAINT_FLAG_GRAPHICS_LAYER,
        ModifierElement::Blur { .. } => PAINT_FLAG_BLUR | PAINT_FLAG_MAIN_PASS,
        ModifierElement::BackdropBlur { .. } => PAINT_FLAG_BACKDROP_BLUR,
        ModifierElement::TextFieldVisual { .. } => PAINT_FLAG_TEXT_FIELD | PAINT_FLAG_MAIN_PASS,
        ModifierElement::NoFocusRing => PAINT_FLAG_NO_FOCUS_RING,
        ModifierElement::Focusable { interaction: Some(_) } => PAINT_FLAG_FOCUSABLE,
        ModifierElement::CustomDraw { .. } => PAINT_FLAG_CUSTOM_DRAW | PAINT_FLAG_MAIN_PASS,
        ModifierElement::Visible { .. } => PAINT_FLAG_HAS_VISIBLE,
        ModifierElement::ItemAnimationHost(_) => PAINT_FLAG_ITEM_HOST,
        ModifierElement::ClipScrollableContainer { .. } => PAINT_FLAG_CLIP_SCROLLABLE,
        ModifierElement::TextPaint { .. } => PAINT_FLAG_TEXT_PAINT,
        ModifierElement::DrawIcon { .. }
        | ModifierElement::ImageContent { .. }
        | ModifierElement::Background { .. }
        | ModifierElement::BackgroundBrush { .. }
        | ModifierElement::Border { .. } => PAINT_FLAG_MAIN_PASS,
        ModifierElement::Size { .. }
        | ModifierElement::FillMaxWidth { .. }
        | ModifierElement::FillMaxHeight { .. }
        | ModifierElement::FillMaxSize { .. } => PAINT_FLAG_SIZE_OR_FILL,
        ModifierElement::TextContent { overflow, .. } => {
            if *overflow == crate::text::TextOverflow::Visible {
                PAINT_FLAG_TEXT_VISIBLE | PAINT_FLAG_MAIN_PASS
            } else {
                PAINT_FLAG_MAIN_PASS
            }
        }
        ModifierElement::RichTextContent { overflow, .. } => {
            if *overflow == crate::text::TextOverflow::Visible {
                PAINT_FLAG_TEXT_VISIBLE
            } else {
                0
            }
        }
        _ => 0,
    }
}

#[derive(Debug, Clone)]
pub struct Modifier {
    elements: Vec<ModifierElement>,
    nodes: Vec<ModifierNode>,
    /// The written order of `elements` and `nodes`, as indices into them.
    chain: Vec<crate::modifier::element::ChainEntry>,
    /// Bitmask summarizing paint-relevant elements for O(1) pass skips.
    paint_flags: u32,
}

impl Modifier {
    /// Creates an empty Modifier chain
    pub fn new() -> Self {
        Modifier {
            elements: Vec::new(),
            nodes: Vec::new(),
            chain: Vec::new(),
            paint_flags: 0,
        }
    }

    #[inline]
    pub(crate) fn paint_flags(&self) -> u32 {
        self.paint_flags
    }

    /// Internal method: appends one element and returns a new Modifier
    pub(crate) fn push(mut self, element: ModifierElement) -> Self {
        self.paint_flags |= element_paint_flags(&element);
        let index = self.elements.len() as u32;
        self.elements.push(element);
        self.chain
            .push(crate::modifier::element::ChainEntry::Element(index));
        self
    }

    /// Attach the container's item-animation host so the renderer can draw its exit pictures
    /// inside the container's own scroll clip and translate.
    pub(crate) fn with_item_animation_host(
        self,
        host: crate::layout::item_animation::ItemAnimationHost,
    ) -> Self {
        self.push(ModifierElement::ItemAnimationHost(host))
    }

    /// Merges all elements of another Modifier chain (appended to the end).
    ///
    /// Equivalent to Compose's `Modifier.then(other)`, used to overlay two independent Modifier chains.
    ///
    /// # Example
    /// ```ignore
    /// let base = Modifier::new().size(100, 50).background(RED);
    /// let extra = Modifier::new().padding(8).clickable(|| {});
    /// let combined = base.then(extra);
    /// // combined = size(100,50) → background(RED) → padding(8) → clickable
    /// ```
    pub fn then(mut self, other: Modifier) -> Self {
        let element_base = self.elements.len() as u32;
        let node_base = self.nodes.len() as u32;
        self.paint_flags |= other.paint_flags;
        self.elements.extend(other.elements);
        self.nodes.extend(other.nodes);
        // `other`'s chain is relative to its own vectors; rebase it onto the merged ones.
        self.chain
            .extend(other.chain.into_iter().map(|entry| match entry {
                crate::modifier::element::ChainEntry::Element(index) => {
                    crate::modifier::element::ChainEntry::Element(index + element_base)
                }
                crate::modifier::element::ChainEntry::Node(index) => {
                    crate::modifier::element::ChainEntry::Node(index + node_base)
                }
            }));
        debug_assert_eq!(
            self.chain.len(),
            self.elements.len() + self.nodes.len(),
            "every element and node has exactly one chain entry"
        );
        self
    }

    /// Walk the elements and nodes in the order they were WRITTEN.
    ///
    /// The two vectors stay separate because most readers want only one of them; this is the view
    /// for anything that has to respect the written order (the node lifecycle today, render and
    /// input ordering in a later step).
    pub(crate) fn chain(&self) -> impl Iterator<Item = crate::modifier::element::ChainRef<'_>> {
        self.chain.iter().filter_map(move |entry| match *entry {
            crate::modifier::element::ChainEntry::Element(index) => self
                .elements
                .get(index as usize)
                .map(crate::modifier::element::ChainRef::Element),
            crate::modifier::element::ChainEntry::Node(index) => self
                .nodes
                .get(index as usize)
                .map(crate::modifier::element::ChainRef::Node),
        })
    }

    /// The drag source declared on this node, if any.
    #[allow(clippy::type_complexity)]
    pub(crate) fn drag_source(
        &self,
    ) -> Option<
        &std::sync::Arc<
            dyn Fn() -> crate::input::drag_and_drop::DragAndDropTransferData + Send + Sync,
        >,
    > {
        self.elements.iter().find_map(|element| match element {
            ModifierElement::DragSource { data, .. } => Some(data),
            _ => None,
        })
    }

    /// The drag preview declared on this node, if any.
    pub(crate) fn drag_source_preview(&self) -> Option<&crate::input::drag_and_drop::DragPreview> {
        self.elements.iter().find_map(|element| match element {
            ModifierElement::DragSource { preview, .. } => preview.as_ref(),
            _ => None,
        })
    }

    /// The drag target declared on this node, if any.
    pub(crate) fn drag_target(
        &self,
    ) -> Option<&std::sync::Arc<dyn crate::input::drag_and_drop::DragAndDropTarget>> {
        self.elements.iter().find_map(|element| match element {
            ModifierElement::DragTarget(target) => Some(target),
            _ => None,
        })
    }

    /// Returns a read-only reference to all elements
    pub(crate) fn elements(&self) -> &[ModifierElement] {
        &self.elements
    }

    pub(crate) fn plain_label_content(&self) -> Option<&String> {
        match self.elements.as_slice() {
            [ModifierElement::TextContent { content, on_text_layout: None, .. }]
                if self.nodes.is_empty() => Some(content),
            _ => None,
        }
    }

    pub(crate) fn plain_label_content_mut(&mut self) -> Option<&mut String> {
        match self.elements.as_mut_slice() {
            [ModifierElement::TextContent { content, on_text_layout: None, .. }]
                if self.nodes.is_empty() => Some(content),
            _ => None,
        }
    }

    /// Split this chain into the half a PARENT container reads and the half that paints/measures.
    ///
    /// Compose keeps those on two channels: the modifier chain, and the parent data a container
    /// reads back off the resulting `Placeable` (`RowColumnParentData`, written by
    /// `LayoutWeightNode.modifyParentData` — `foundation-layout/RowColumnImpl.kt:485-492`). winia has
    /// no `Placeable`, so a container asks `nodes[child].modifier` instead, which is equivalent
    /// *until* a component inserts a node of its own: `Card` and `Button` wrap themselves for the
    /// 48 dp touch target, and the caller's `weight`/`align`/`gridItem` then sit one level too deep
    /// to be seen (measured: three weighted clickable cards each measured 48 dp instead of sharing
    /// the row).
    ///
    /// So a wrapping component hands the first half to the wrapper and keeps the second inside —
    /// the same division Compose gets for free. The elements are MOVED, not copied: leaving them on
    /// the inner node as well would apply `AlignSelf` twice (once by the `Row`, once by the wrapper's
    /// own `Box`).
    pub(crate) fn split_parent_data(mut self) -> (Modifier, Modifier) {
        debug_assert_eq!(
            self.chain.len(),
            self.elements.len() + self.nodes.len(),
            "the chain must cover every element and node before it is split"
        );
        // The chain is rebuilt rather than partitioned: the split REDEFINES the order across the two
        // halves (the wrapper's elements first, the inner one's elements then its nodes), so carrying
        // the original indices over would name the wrong element.
        let mut layout = Vec::new();
        let mut layout_chain = Vec::new();
        let mut layout_flags = 0u32;
        let mut rest = Vec::new();
        let mut rest_chain = Vec::new();
        let mut rest_flags = self.paint_flags & PAINT_FLAG_DRAW;
        // Element indices increase along the chain, so one iterator walks them all.
        let mut source = std::mem::take(&mut self.elements).into_iter();
        let mut seen = 0usize;
        for entry in std::mem::take(&mut self.chain) {
            match entry {
                crate::modifier::element::ChainEntry::Element(index) => {
                    debug_assert_eq!(index as usize, seen, "the chain names elements in order");
                    seen += 1;
                    let element = source.next().expect("every index names a real element");
                    if element.is_parent_data() {
                        layout_chain.push(crate::modifier::element::ChainEntry::Element(
                            layout.len() as u32,
                        ));
                        layout_flags |= element_paint_flags(&element);
                        layout.push(element);
                    } else {
                        rest_chain.push(crate::modifier::element::ChainEntry::Element(
                            rest.len() as u32
                        ));
                        rest_flags |= element_paint_flags(&element);
                        rest.push(element);
                    }
                }
                crate::modifier::element::ChainEntry::Node(index) => {
                    rest_chain.push(crate::modifier::element::ChainEntry::Node(index));
                }
            }
        }
        (
            Modifier {
                elements: layout,
                nodes: Vec::new(),
                chain: layout_chain,
                paint_flags: layout_flags,
            },
            Modifier {
                elements: rest,
                nodes: self.nodes,
                chain: rest_chain,
                paint_flags: rest_flags,
            },
        )
    }

    // ── Node track (experimental open extension point) ──

    /// Append a draw node (renders at the background layer, after the enum chain).
    pub fn draw_node(self, node: impl DrawNode + 'static) -> Self {
        self.push_node(ModifierNode::Draw(std::sync::Arc::new(node)))
    }

    /// Compose's `Modifier.drawWithCache`: `build` runs once per (size, density) and `draw` receives
    /// the cached value on every paint. What the cache is for: a Skia shader, a paragraph, a
    /// geometry path — anything whose construction should not repeat 60 times a second.
    pub fn draw_with_cache<C: Send + Sync + 'static>(
        self,
        build: impl Fn(DrawCacheScope) -> C + Send + Sync + 'static,
        draw: impl Fn(&C, &skia_safe::Canvas, skia_safe::Rect) + Send + Sync + 'static,
    ) -> Self {
        self.draw_node(DrawCacheNode {
            build: std::sync::Arc::new(build),
            draw: std::sync::Arc::new(draw),
            cache: std::sync::Mutex::new(None),
        })
    }

    /// Append a wrapping draw node (before at the background layer, after above
    /// content — after children and ripple, inside the scroll translate).
    pub fn draw_wrap_node(self, node: impl DrawWrapNode + 'static) -> Self {
        self.push_node(ModifierNode::DrawWrap(std::sync::Arc::new(node)))
    }

    /// Appends a click node (participates in click dispatch at the same priority as the Clickable enum).
    pub fn click_node(self, node: impl ClickNode + 'static) -> Self {
        self.push_node(ModifierNode::Click(std::sync::Arc::new(node)))
    }

    /// Appends a pointer node (participates in tunnel/bubble dispatch with the same semantics as the PointerEvent enum).
    pub fn pointer_node(self, node: impl PointerNode + 'static) -> Self {
        self.push_node(ModifierNode::Pointer(std::sync::Arc::new(node)))
    }

    /// Appends a keyboard node (participates in tunnel/bubble dispatch with the same semantics as the KbEvent enum).
    pub fn key_node(self, node: impl KeyNode + 'static) -> Self {
        self.push_node(ModifierNode::Key(std::sync::Arc::new(node)))
    }

    /// Appends a layout node of type A (constraint transform — applied serially after resolved_size, before padding).
    pub fn layout_node(self, node: impl LayoutModifierNode + 'static) -> Self {
        self.push_node(ModifierNode::Layout(std::sync::Arc::new(node)))
    }

    pub(crate) fn push_node(mut self, node: ModifierNode) -> Self {
        if matches!(node, ModifierNode::Draw(_) | ModifierNode::DrawWrap(_)) {
            self.paint_flags |= PAINT_FLAG_DRAW;
        }
        let index = self.nodes.len() as u32;
        self.nodes.push(node);
        self.chain
            .push(crate::modifier::element::ChainEntry::Node(index));
        self
    }

    /// Returns a read-only reference to all open nodes
    #[allow(dead_code)] // the tests in this file call it
    pub(crate) fn modifier_nodes(&self) -> &[ModifierNode] {
        &self.nodes
    }

    /// Open draw-node iteration (render pipeline — background layer, after the enum chain).
    pub(crate) fn draw_nodes(&self) -> impl Iterator<Item = &std::sync::Arc<dyn DrawNode>> {
        self.nodes.iter().filter_map(|n| match n {
            ModifierNode::Draw(d) => Some(d),
            _ => None,
        })
    }

    /// Open wrapping-draw-node iteration (render pipeline — before at the background
    /// layer, after above content).
    pub(crate) fn draw_wrap_nodes(
        &self,
    ) -> impl Iterator<Item = &std::sync::Arc<dyn DrawWrapNode>> {
        self.nodes.iter().filter_map(|n| match n {
            ModifierNode::DrawWrap(w) => Some(w),
            _ => None,
        })
    }

    /// Open pointer-node iteration (for the input pipeline — interleaved dispatch in the same order as the PointerEvent enum).
    pub(crate) fn pointer_nodes(&self) -> impl Iterator<Item = &std::sync::Arc<dyn PointerNode>> {
        self.nodes.iter().filter_map(|n| match n {
            ModifierNode::Pointer(p) => Some(p),
            _ => None,
        })
    }

    /// Open keyboard-node iteration (for the input pipeline — interleaved dispatch in the same order as the KbEvent enum).
    pub(crate) fn key_nodes(&self) -> impl Iterator<Item = &std::sync::Arc<dyn KeyNode>> {
        self.nodes.iter().filter_map(|n| match n {
            ModifierNode::Key(k) => Some(k),
            _ => None,
        })
    }

    /// Open layout-node iteration (for the measure pipeline — transforms constraints serially after resolved_size).
    pub(crate) fn layout_nodes(
        &self,
    ) -> impl Iterator<Item = &std::sync::Arc<dyn LayoutModifierNode>> {
        self.nodes.iter().filter_map(|n| match n {
            ModifierNode::Layout(l) => Some(l),
            _ => None,
        })
    }

    /// Whether layout nodes exist (for measure early exit — P2-2).
    pub(crate) fn has_layout_nodes(&self) -> bool {
        self.nodes
            .iter()
            .any(|n| matches!(n, ModifierNode::Layout(_)))
    }

    // ── Pilot nodes (exp/modifier-node): node equivalents of Background/Clickable ──
    // See the `node_track_*` tests at the end of this file for usage examples. Third-party custom behaviors
    // implement the DrawNode/ClickNode traits in this shape, without changing the core enums or pipeline matches.
}

impl Default for Modifier {
    fn default() -> Self {
        Self::new()
    }
}

// ── Query methods: layout parameter extraction ──

// ── ScrollState ──

/// Text drawing parameters supported by TextField (drawn 4dp below the container bottom)
#[derive(Clone, Debug, PartialEq)]
pub struct SupportingVisual {
    pub content: String,
    pub font_size: f32,
    pub font_weight: crate::text::FontWeight,
    pub font_style: crate::text::FontSlant,
    pub letter_spacing: f32,
    pub line_height: Option<f32>,
    pub color: Color,
}

impl SupportingVisual {
    pub fn height(&self) -> f32 {
        4.0 + self.line_height.unwrap_or(self.font_size * 1.4)
    }
}

pub use crate::scroll::state::ScrollState;
/// Scroll state, aligned with Compose ScrollState

#[cfg(test)]
pub(crate) use crate::scroll::state::snap_target;

pub use crate::focus::FocusRequester;
pub(crate) use crate::focus::{FocusWindowGuard, focus_window, take_focus_commands};

// ── Tests ──

#[cfg(test)]
mod tests;

// ── RichSpanStyle ──

mod debug;
mod param_eq;
mod query;

// `debug-server` builds the tree JSON outside a test build, and the tree includes each open
// node's key (`debug::server::describe_modifier`).
#[cfg(any(test, feature = "debug-server"))]
pub(crate) use param_eq::node_key_of;

#[cfg(test)]
mod param_eq_tests;

mod element;

pub(crate) use element::{ChainEntry, ChainRef};

use element::DrawCacheNode;
pub use element::*;
pub(crate) use element::{ModifierElement, SizeStep};

mod builders;

/// The text payload's extra parameters — see `builders::draw::TextExtras`.
pub(crate) use builders::draw::TextExtras;
