use super::param_eq::merge_graphics_params;
use super::*;

impl Modifier {
    /// Accumulated padding on all four sides (start, top, end, bottom each independent) —
    /// the base query for asymmetric padding; all other query methods derive from it.
    /// Dynamic values (State/closures) are evaluated here (reading State during
    /// measure/layout registers a layout dependency — animation updates State → node re-measure)
    /// Layout direction element: returns the direction it overrides (None if absent — inherit from parent scope)
    pub fn get_layout_direction(&self) -> Option<crate::layout::LayoutDirection> {
        self.elements.iter().find_map(|el| match el {
            ModifierElement::LayoutDirection(d) => Some(*d),
            _ => None,
        })
    }

    /// This node's sibling paint order (`Modifier::z_index`); `None` means "tree order", which is what
    /// everything that does not set it gets.
    pub fn get_z_index(&self) -> Option<f32> {
        self.elements.iter().find_map(|el| match el {
            ModifierElement::ZIndex(z) => Some(*z),
            _ => None,
        })
    }

    pub fn get_padding_sides(&self) -> (f32, f32, f32, f32) {
        let resolve = |d: &Dimension| -> f32 { d.to_logical_px() };
        let (mut s, mut t, mut e, mut b) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for el in &self.elements {
            if let ModifierElement::PaddingSides {
                start,
                top,
                end,
                bottom,
            } = el
            {
                s += resolve(start);
                t += resolve(top);
                e += resolve(end);
                b += resolve(bottom);
            }
        }
        (s, t, e, b)
    }

    /// Horizontal padding — returns (start, end) (each independent, differs when asymmetric)
    /// The inset element at a chain index — either kind — for the walk's `SizeStep::InsetPadding` /
    /// `SizeStep::ConsumeInsets`. The controller is cloned out because the step list is `Copy`.
    pub(crate) fn inset_at(
        &self,
        index: usize,
    ) -> Option<(
        crate::window::insets::InsetsKind,
        crate::window::insets::WindowInsetsController,
    )> {
        let element = self.elements.get(index)?;
        debug_assert!(
            matches!(
                element,
                ModifierElement::WindowInsetsPadding { .. }
                    | ModifierElement::ConsumeWindowInsets { .. }
            ),
            "inset step index {index} does not point at an inset element — `size_steps` and `elements` disagree"
        );
        match element {
            ModifierElement::WindowInsetsPadding { kind, controller }
            | ModifierElement::ConsumeWindowInsets { kind, controller } => {
                Some((*kind, controller.clone()))
            }
            _ => None,
        }
    }

    /// The inset-SIZE element at a chain index, for the walk's `SizeStep::InsetSize`: the side it
    /// measures from as well as the inset it reads.
    pub(crate) fn inset_size_at(
        &self,
        index: usize,
    ) -> Option<(
        crate::window::insets::InsetsKind,
        crate::window::insets::WindowInsetsController,
        crate::modifier::InsetSizeSide,
    )> {
        match self.elements.get(index)? {
            ModifierElement::WindowInsetsSize {
                kind,
                controller,
                side,
            } => Some((*kind, controller.clone(), *side)),
            _ => None,
        }
    }

    pub fn get_padding_horizontal(&self) -> (f32, f32) {
        let (s, _, e, _) = self.get_padding_sides();
        (s, e)
    }

    /// Vertical padding — returns (top, bottom) (each independent, differs when asymmetric)
    pub fn get_padding_vertical(&self) -> (f32, f32) {
        let (_, t, _, b) = self.get_padding_sides();
        (t, b)
    }

    /// Total accumulated padding — returns (start+end, top+bottom)
    pub fn get_padding_values(&self) -> (f32, f32) {
        let (s, t, e, b) = self.get_padding_sides();
        (s + e, t + b)
    }

    /// Fixed size (extracted from the Size modifier)
    pub fn fixed_size(&self) -> Option<(Dimension, Dimension)> {
        for el in &self.elements {
            if let ModifierElement::Size {
                width: SizeValue::Length(w),
                height: SizeValue::Length(h),
            } = el
            {
                return Some((w.clone(), h.clone()));
            }
        }
        None
    }

    /// Resolves the size of Size elements (static/dynamic, each axis resolved independently) — returns the resolved (width, height) values,
    /// None means that axis is unconstrained (Auto/Fill).
    pub fn resolved_size(&self) -> Option<(Option<f32>, Option<f32>)> {
        use crate::runtime::density::current_density;
        use crate::unit::Dp;
        // Merge all Size elements (chain order: the later-pushed outer element wins — a non-None value overrides).
        // ⚠ Cannot just return the first one: `width(300).height(dyn)` are two Size elements,
        // taking only the first would lose height (root cause of min_lines dynamic height failing)
        let mut out: Option<(Option<f32>, Option<f32>)> = None;
        for el in &self.elements {
            if let ModifierElement::Size { width, height } = el {
                let resolve = |sv: &SizeValue| -> Option<f32> {
                    match sv {
                        SizeValue::Length(Dimension::Fixed(v))
                        | SizeValue::Length(Dimension::Dp(Dp(v))) => Some(*v),
                        SizeValue::Length(Dimension::Px(p)) => {
                            Some(p.to_logical(current_density()))
                        }
                        SizeValue::Auto => None,
                        SizeValue::Length(Dimension::Dynamic(f)) => Some(f()),
                        // An intrinsic request carries no number: it is resolved by the measure
                        // pipeline (`layout::node`), which fixes the axis to the content's
                        // measurement. Numeric consumers see it as "this axis says nothing".
                        SizeValue::Intrinsic(_) => None,
                    }
                };
                let (w, h) = (resolve(width), resolve(height));
                out = Some(match out {
                    Some((ow, oh)) => (w.or(ow), h.or(oh)),
                    None => (w, h),
                });
            }
        }
        out
    }

    /// Resolves MinWidth/MinHeight elements — returns (min_width, min_height); None means
    /// that axis has no minimum constraint. Dynamic values are evaluated at layout time (State::get registers layout_dep —
    /// animation can drive min size, re-measuring only without re-composition).
    pub fn min_size_constraint(&self) -> (Option<f32>, Option<f32>) {
        let resolve = |d: &Dimension| -> f32 { d.to_logical_px() };
        let mut out = (None, None);
        for el in &self.elements {
            match el {
                ModifierElement::MinWidth { value } => out.0 = Some(resolve(value)),
                ModifierElement::MinHeight { value } => out.1 = Some(resolve(value)),
                _ => {}
            }
        }
        out
    }

    /// The size-shaping elements in CHAIN ORDER: fixed sizes, `aspectRatio`, the min/max nodes, the
    /// range nodes (`widthIn`/`sizeIn`/`required*In`) and `wrapContent`.
    ///
    /// Compose nests one layout node per call and feeds each one the constraints the previous one
    /// produced, so every node's output range is a sub-range of its input's and the OUTER call
    /// decides a conflict: `.widthIn(max = 200.dp).widthIn(min = 300.dp)` measures 200, the reverse
    /// measures 300. [`Self::min_size_constraint`] and [`Self::max_size_constraint`] scan
    /// position-independently and collapse that away, so the measure pipeline replays the order with
    /// this instead. Dimensions are resolved here, during measure, so a `Dimension::Dynamic` registers
    /// its layout dependency and animates through layout.
    pub(crate) fn size_steps(&self) -> Vec<SizeStep> {
        let resolve = |d: &Dimension| -> f32 { d.to_logical_px() };
        let opt = |d: &Option<Dimension>| d.as_ref().map(resolve);
        let mut out = Vec::new();
        for (index, el) in self.elements.iter().enumerate() {
            match el {
                ModifierElement::Size { width, height } => {
                    let iw = matches!(width, SizeValue::Intrinsic(_));
                    let ih = matches!(height, SizeValue::Intrinsic(_));
                    if iw || ih {
                        out.push(SizeStep::Intrinsic {
                            width: iw,
                            height: ih,
                        });
                    }
                    let (w, h) = (width.to_logical_px(), height.to_logical_px());
                    if w.is_some() || h.is_some() {
                        out.push(SizeStep::Size {
                            width: w,
                            height: h,
                        });
                    }
                }
                ModifierElement::RequiredSize { width, height } => {
                    let iw = matches!(width.as_ref(), Some(SizeValue::Intrinsic(_)));
                    let ih = matches!(height.as_ref(), Some(SizeValue::Intrinsic(_)));
                    if iw || ih {
                        out.push(SizeStep::Intrinsic {
                            width: iw,
                            height: ih,
                        });
                    }
                    let w = width.as_ref().and_then(|v| v.to_logical_px());
                    let h = height.as_ref().and_then(|v| v.to_logical_px());
                    if w.is_some() || h.is_some() {
                        out.push(SizeStep::RequiredSize {
                            width: w,
                            height: h,
                        });
                    }
                }
                ModifierElement::FillMaxWidth { fraction } => out.push(SizeStep::Fill {
                    width: Some(*fraction),
                    height: None,
                }),
                ModifierElement::FillMaxHeight { fraction } => out.push(SizeStep::Fill {
                    width: None,
                    height: Some(*fraction),
                }),
                ModifierElement::FillMaxSize { fraction } => out.push(SizeStep::Fill {
                    width: Some(*fraction),
                    height: Some(*fraction),
                }),
                ModifierElement::MinWidth { value } => out.push(SizeStep::MinWidth(resolve(value))),
                ModifierElement::MaxWidth { value } => out.push(SizeStep::MaxWidth(resolve(value))),
                ModifierElement::MinHeight { value } => {
                    out.push(SizeStep::MinHeight(resolve(value)))
                }
                ModifierElement::MaxHeight { value } => {
                    out.push(SizeStep::MaxHeight(resolve(value)))
                }
                ModifierElement::SizeIn {
                    min_width,
                    min_height,
                    max_width,
                    max_height,
                    enforce_incoming,
                } => out.push(SizeStep::SizeIn {
                    min_width: opt(min_width),
                    min_height: opt(min_height),
                    max_width: opt(max_width),
                    max_height: opt(max_height),
                    enforce_incoming: *enforce_incoming,
                }),
                ModifierElement::DefaultMinSize {
                    min_width,
                    min_height,
                } => out.push(SizeStep::DefaultMin {
                    min_width: opt(min_width),
                    min_height: opt(min_height),
                }),
                // Insets are chain steps too: an inset has a position, and a size written inside
                // it must see the deflated range (the reviewer's "one place the two kinds of padding
                // differ"). The walk resolves the value; this only carries the element index.
                ModifierElement::WindowInsetsPadding { .. } => {
                    out.push(SizeStep::InsetPadding(index))
                }
                ModifierElement::WindowInsetsSize { .. } => out.push(SizeStep::InsetSize(index)),
                ModifierElement::ConsumeWindowInsets { .. } => {
                    out.push(SizeStep::ConsumeInsets(index))
                }
                ModifierElement::PaddingSides {
                    start,
                    top,
                    end,
                    bottom,
                } => out.push(SizeStep::Padding {
                    start: resolve(start),
                    top: resolve(top),
                    end: resolve(end),
                    bottom: resolve(bottom),
                }),
                ModifierElement::AspectRatio {
                    ratio,
                    match_height_first,
                } => out.push(SizeStep::AspectRatio {
                    ratio: *ratio,
                    match_height_first: *match_height_first,
                }),
                ModifierElement::WrapContent {
                    width,
                    height,
                    align,
                    unbounded,
                } => out.push(SizeStep::Wrap {
                    width: *width,
                    height: *height,
                    align: *align,
                    unbounded: *unbounded,
                }),
                _ => {}
            }
        }
        out
    }

    /// Resolve the MaxWidth/MaxHeight elements — `(max_width, max_height)`, `None` for an
    /// axis with no cap. Dynamic values are evaluated during layout (a `State::get` registers
    /// a layout dependency, so an animation can drive the cap without recomposing).
    pub fn max_size_constraint(&self) -> (Option<f32>, Option<f32>) {
        let resolve = |d: &Dimension| -> f32 { d.to_logical_px() };
        let mut out = (None, None);
        for el in &self.elements {
            match el {
                ModifierElement::MaxWidth { value } => out.0 = Some(resolve(value)),
                ModifierElement::MaxHeight { value } => out.1 = Some(resolve(value)),
                _ => {}
            }
        }
        out
    }

    /// Whether to fill the maximum width
    pub fn is_fill_max_width(&self) -> bool {
        self.elements.iter().any(|el| {
            matches!(
                el,
                ModifierElement::FillMaxWidth { .. } | ModifierElement::FillMaxSize { .. }
            )
        })
    }

    /// Whether to fill the maximum height
    pub fn is_fill_max_height(&self) -> bool {
        self.elements.iter().any(|el| {
            matches!(
                el,
                ModifierElement::FillMaxHeight { .. } | ModifierElement::FillMaxSize { .. }
            )
        })
    }

    /// Vertical scroll state (if a VerticalScroll modifier is present)
    /// The orientation declared by `clipScrollableContainer`, if the chain carries it.
    pub fn clip_scrollable_vertical(&self) -> Option<bool> {
        self.elements.iter().find_map(|el| match el {
            ModifierElement::ClipScrollableContainer { vertical } => Some(*vertical),
            _ => None,
        })
    }

    /// The overscroll effect attached to this chain, if any.
    /// Whether an effect is already attached (the builders use it to avoid a second one).
    pub fn has_overscroll(&self) -> bool {
        self.elements
            .iter()
            .any(|el| matches!(el, ModifierElement::Overscroll { .. }))
    }

    pub fn overscroll_effect(&self) -> Option<&crate::overscroll::OverscrollEffect> {
        // LAST wins: `vertical_scroll` attaches the ambient effect itself, so a caller writing
        // `.vertical_scroll(s).overscroll(&mine)` must get THEIRS, not the one the builder added.
        self.elements.iter().rev().find_map(|el| match el {
            ModifierElement::Overscroll { effect } => Some(effect),
            _ => None,
        })
    }

    /// Whether this item carries the animation contract (`Modifier::animate_item`).
    /// Item-aware layouts (lazy lists and flows) honor it directly.
    pub fn has_animate_item(&self) -> bool {
        self.animate_item_spec().is_some()
    }

    /// The container's item-animation host, when this modifier belongs to an item-aware layout.
    pub(crate) fn item_animation_host(
        &self,
    ) -> Option<&crate::layout::item_animation::ItemAnimationHost> {
        self.elements.iter().find_map(|el| match el {
            ModifierElement::ItemAnimationHost(host) => Some(host),
            _ => None,
        })
    }

    /// The item placement/fade contract attached with `Modifier::animate_item`.
    pub(crate) fn animate_item_spec(&self) -> Option<crate::animation::item::ItemAnimationSpec> {
        self.elements.iter().find_map(|el| match el {
            ModifierElement::AnimateItem(spec) => Some(spec.clone()),
            _ => None,
        })
    }

    /// Whether gestures must skip this node's scroll container (see
    /// [`ModifierElement::ScrollInputDisabled`]): the container still clips and still answers a
    /// programmatic scroll, it just does not take a drag or a wheel.
    pub fn is_scroll_input_disabled(&self) -> bool {
        self.elements
            .iter()
            .any(|el| matches!(el, ModifierElement::ScrollInputDisabled))
    }

    pub fn vertical_scroll_state(&self) -> Option<&ScrollState> {
        for el in &self.elements {
            if let ModifierElement::VerticalScroll { state, .. } = el {
                return Some(state);
            }
        }
        None
    }

    /// The lazy list's content-height State, when a LazyScroll modifier is present.
    pub fn lazy_scroll_content_height(&self) -> Option<&crate::runtime::state::Backchannel<f32>> {
        for el in &self.elements {
            if let ModifierElement::LazyScroll { content_height, .. } = el {
                return Some(content_height);
            }
        }
        None
    }

    /// The horizontal scroll state, when a HorizontalScroll modifier is present.
    /// Whether the vertical scroll at this node is reversed (offset 0 = the content's end).
    pub fn is_vertical_scroll_reversed(&self) -> Option<bool> {
        self.elements.iter().find_map(|el| match el {
            ModifierElement::VerticalScroll { reverse, .. } => Some(*reverse),
            _ => None,
        })
    }

    pub fn horizontal_scroll_state(&self) -> Option<&ScrollState> {
        for el in &self.elements {
            if let ModifierElement::HorizontalScroll { state, .. } = el {
                return Some(state);
            }
        }
        None
    }

    /// The hoisted text-field scroll state, when a `TextFieldScroll` element is present
    /// (mounted on the input leaf by `TextField::scroll_state`).
    pub fn text_field_scroll_state(
        &self,
    ) -> Option<&crate::components::text_field::TextFieldScrollState> {
        for el in &self.elements {
            if let ModifierElement::TextFieldScroll { state } = el {
                return Some(state);
            }
        }
        None
    }

    /// Whether horizontal scrolling is reversed (`None` = no horizontal container) - what the
    /// scrollbar's horizontal reverse mirroring reads (P2-3: the offset semantics are mirrored, so
    /// the bar has to travel with the content).
    pub fn is_horizontal_scroll_reversed(&self) -> Option<bool> {
        for el in &self.elements {
            if let ModifierElement::HorizontalScroll { reverse, .. } = el {
                return Some(*reverse);
            }
        }
        None
    }

    /// The nested-scroll connection on this node.
    pub fn nested_scroll_connection(
        &self,
    ) -> Option<Arc<dyn crate::nested_scroll::NestedScrollConnection>> {
        self.elements.iter().find_map(|el| match el {
            ModifierElement::NestedScroll { connection } => Some(connection.clone()),
            _ => None,
        })
    }

    /// Layout weight (used by Column/Row)
    pub fn get_layout_weight(&self) -> Option<f32> {
        for el in &self.elements {
            if let ModifierElement::LayoutWeight { weight, .. } = el {
                return Some(*weight);
            }
        }
        None
    }

    /// Whether a weighted node fills its share. `None` when the node carries no weight; a node
    /// with a weight but no explicit `fill` reads as `true`, the `Modifier::layout_weight` default.
    pub fn get_layout_weight_fill(&self) -> Option<bool> {
        for el in &self.elements {
            if let ModifierElement::LayoutWeight { fill, .. } = el {
                return Some(*fill);
            }
        }
        None
    }

    /// Test marker (for locating in the debug tree / UI tests)
    pub fn get_test_tag(&self) -> Option<&str> {
        self.elements.iter().find_map(|el| {
            if let ModifierElement::TestTag { tag } = el {
                Some(tag.as_str())
            } else {
                None
            }
        })
    }

    /// The aspect-ratio element, if any: `(ratio, match_height_first)`.
    ///
    /// The MEASURE path consumes it through `SizeStep::AspectRatio`, in chain order; this getter
    /// exists for the intrinsic path, where the ratio answers from the OTHER axis the way Compose's
    /// `AspectRatioNode` does.
    pub fn aspect_ratio_constraint(&self) -> Option<(f32, bool)> {
        self.elements.iter().find_map(|el| match el {
            ModifierElement::AspectRatio {
                ratio,
                match_height_first,
            } => Some((*ratio, *match_height_first)),
            _ => None,
        })
    }

    /// Forced size (None on an axis = unconstrained)
    ///
    /// Only numeric axes are reported here; an intrinsic request
    /// (`requiredWidth(IntrinsicSize::Max)`) carries no number and is handled by the measure
    /// pipeline together with `Modifier::width/height(IntrinsicSize)` — see
    /// [`Modifier::intrinsic_width_request`].
    pub fn required_size_constraint(&self) -> Option<(Option<f32>, Option<f32>)> {
        // A required size is a SIZE: `requiredWidth(IntrinsicSize)` is a real Compose overload, so
        // the layout modes stay, and only a numeric axis is reported here.
        self.elements.iter().find_map(|el| {
            if let ModifierElement::RequiredSize { width, height } = el {
                Some((
                    width.as_ref().and_then(|v| v.to_logical_px()),
                    height.as_ref().and_then(|v| v.to_logical_px()),
                ))
            } else {
                None
            }
        })
    }

    /// The width axis's intrinsic request, if this chain has one — Compose's
    /// `Modifier.width(IntrinsicSize)` / `requiredWidth(IntrinsicSize)`.
    ///
    /// Returns `(which measurement, enforce_incoming)`. `enforce_incoming` is `true` for the
    /// `width`/`height` form (the incoming constraints may override the result, Compose's
    /// `SizeNode(enforceIncoming = true)`) and `false` for the `required*` form, which ignores
    /// them. Numeric `size`/`sizeIn` modifiers win over it: the measure pipeline applies them
    /// first, and a fixed axis needs no intrinsic measurement.
    pub fn intrinsic_width_request(&self) -> Option<(IntrinsicSize, bool)> {
        self.intrinsic_request(true)
    }

    /// The height axis's intrinsic request — see [`Modifier::intrinsic_width_request`].
    pub fn intrinsic_height_request(&self) -> Option<(IntrinsicSize, bool)> {
        self.intrinsic_request(false)
    }

    fn intrinsic_request(&self, horizontal: bool) -> Option<(IntrinsicSize, bool)> {
        let pick = |sv: &SizeValue| match sv {
            SizeValue::Intrinsic(s) => Some(*s),
            _ => None,
        };
        for el in &self.elements {
            let found = match el {
                ModifierElement::Size { width, height } => {
                    pick(if horizontal { width } else { height }).map(|s| (s, true))
                }
                ModifierElement::RequiredSize { width, height } => {
                    let axis = if horizontal { width } else { height };
                    axis.as_ref().and_then(pick).map(|s| (s, false))
                }
                _ => None,
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// The alignment line this child asks to be aligned by, if any (Compose's `alignBy`).
    pub fn get_align_by(&self) -> Option<crate::layout::AlignmentLine> {
        for el in &self.elements {
            if let ModifierElement::AlignBy { line } = el {
                return Some(*line);
            }
        }
        None
    }

    /// The FlowRow fill fraction on this child, if any (Compose's `fillMaxRowHeight`).
    pub fn get_fill_max_row_height(&self) -> Option<f32> {
        self.elements.iter().find_map(|el| match el {
            ModifierElement::FillMaxRowHeight { fraction } => Some(*fraction),
            _ => None,
        })
    }

    /// The FlowColumn fill fraction on this child, if any (Compose's `fillMaxColumnWidth`).
    pub fn get_fill_max_column_width(&self) -> Option<f32> {
        self.elements.iter().find_map(|el| match el {
            ModifierElement::FillMaxColumnWidth { fraction } => Some(*fraction),
            _ => None,
        })
    }

    /// Every `paddingFrom` on this modifier, in chain order — one entry per element, because
    /// `padding_from_baseline(top, bottom)` is two of them and both are in force (Compose chains the
    /// same way, `foundation/layout/AlignmentLine.kt:144`).
    ///
    /// The lines this node reports itself, each with the closure that positions it from the measured
    /// size — [`Modifier::alignment_line`]. Read after the content is measured, since that is when a
    /// closure over the size can run.
    pub fn get_alignment_line_values(
        &self,
    ) -> Vec<(
        crate::layout::AlignmentLine,
        std::sync::Arc<dyn Fn(crate::unit::Size) -> f32 + Send + Sync>,
    )> {
        self.elements
            .iter()
            .filter_map(|el| match el {
                ModifierElement::AlignmentLineValue { line, value } => Some((*line, value.clone())),
                _ => None,
            })
            .collect()
    }

    /// The touch-target minimum this node asks for, if any — the LAST one wins, as a chain of
    /// modifiers would leave the outermost in charge. `Some(0.0)` means "explicitly off".
    pub fn get_minimum_interactive_size(&self) -> Option<f32> {
        self.elements.iter().rev().find_map(|el| match el {
            ModifierElement::MinimumInteractiveSize { size } => Some(*size),
            _ => None,
        })
    }

    /// Applied after the content is measured: it is the content's own alignment line that says how
    /// much padding the node needs.
    pub fn get_padding_from(
        &self,
    ) -> Vec<(crate::layout::AlignmentLine, Option<f32>, Option<f32>)> {
        self.elements
            .iter()
            .filter_map(|el| match el {
                ModifierElement::PaddingFrom {
                    line,
                    before,
                    after,
                } => Some((*line, *before, *after)),
                _ => None,
            })
            .collect()
    }

    /// Cross-axis alignment override (used by Column/Row)
    ///
    /// The LAST element of this kind wins, like every other chain query (a modifier chain reads as
    /// "later overrides earlier"); returning the first made `.align_self(a).align_self(b)` resolve
    /// to `a`.
    pub fn get_align_self(&self) -> Option<crate::layout::Alignment> {
        self.elements.iter().rev().find_map(|el| match el {
            ModifierElement::AlignSelf { alignment } => Some(*alignment),
            _ => None,
        })
    }

    /// Whether this child asked to match its box's size (Compose's `matchParentSize`). Read by
    /// `Box`/`Stack`, which excludes it from the size computation and measures it at the box size.
    pub fn is_match_parent_size(&self) -> bool {
        self.elements
            .iter()
            .any(|el| matches!(el, ModifierElement::MatchParentSize))
    }

    /// The fraction this node fills on its MAIN axis, if it fills one: Compose's
    /// fillMaxWidth/fillMaxHeight, which a FlexBox turns into a grow factor when the item declares
    /// none (FlexBox.kt:365-377, the mainAxisFillFraction fallback).
    pub fn get_main_axis_fill(&self, horizontal: bool) -> Option<f32> {
        self.elements.iter().rev().find_map(|el| match el {
            ModifierElement::FillMaxWidth { fraction } if horizontal => Some(*fraction),
            ModifierElement::FillMaxHeight { fraction } if !horizontal => Some(*fraction),
            ModifierElement::FillMaxSize { fraction } => Some(*fraction),
            _ => None,
        })
    }

    /// A child's flex properties inside a FlexBox — see Modifier::flex. Last wins.
    pub fn get_flex_item(&self) -> Option<crate::layout::flexbox::FlexItemConfig> {
        self.elements.iter().rev().find_map(|el| match el {
            ModifierElement::FlexItem(config) => Some(*config),
            _ => None,
        })
    }

    /// The named area a child asks for inside a `Grid` — see [`Modifier::grid_item_in_area`]. Last
    /// wins, and no such element means "auto-place me".
    pub fn get_grid_item_area(&self) -> Option<u64> {
        self.elements.iter().rev().find_map(|el| match el {
            ModifierElement::GridItemArea { area_id } => Some(*area_id),
            _ => None,
        })
    }

    /// A child's span and cell alignment inside a `Grid` — see [`Modifier::grid_item`]. Last wins.
    pub fn get_grid_item(&self) -> Option<(u32, u32, Option<crate::layout::ContentAlignment>)> {
        self.elements.iter().rev().find_map(|el| match el {
            ModifierElement::GridItem {
                column_span,
                row_span,
                alignment,
            } => Some((*column_span, *row_span, *alignment)),
            _ => None,
        })
    }

    /// Whether this node is painted, hit-tested and exposed to accessibility — Compose's
    /// `Modifier.visible` (`Visible.kt:51`). Last value wins, and no `visible` in the chain means
    /// visible.
    pub fn is_visible(&self) -> bool {
        self.elements
            .iter()
            .rev()
            .find_map(|el| match el {
                ModifierElement::Visible { visible } => Some(*visible),
                _ => None,
            })
            .unwrap_or(true)
    }

    /// Both-axis alignment override, read by `Box`/`Stack` (Compose's `BoxScope.align`). Last wins, as
    /// above.
    pub fn get_content_align_self(&self) -> Option<crate::layout::ContentAlignment> {
        self.elements.iter().rev().find_map(|el| match el {
            ModifierElement::ContentAlignSelf { alignment } => Some(*alignment),
            _ => None,
        })
    }

    /// Focus requester ID
    pub fn focus_requester_id(&self) -> Option<u64> {
        for el in &self.elements {
            if let ModifierElement::FocusRequesterId { id } = el {
                return Some(*id);
            }
        }
        None
    }

    /// Click callback (if a Clickable modifier is present; when there is no enum, falls back to the first ClickNode).
    /// Priority: enum Clickable > node Click (the old behavior takes precedence, keeping the dual-track migration period stable).
    pub fn on_click(&self) -> Option<&Arc<dyn Fn() + Send + Sync>> {
        for el in &self.elements {
            if let ModifierElement::Clickable { on_click, .. } = el {
                return Some(on_click);
            }
        }
        None
    }

    /// Open node click callback (including the callback body — node is a trait object, returns an Arc for dispatch calls).
    /// Single-head semantics (see the ClickNode docs): only the first ClickNode takes effect.
    pub(crate) fn node_click(&self) -> Option<std::sync::Arc<dyn ClickNode>> {
        self.node_clicks().next()
    }

    /// All ClickNodes (under single-head semantics only the first takes effect; the iterator is kept for future multicast/diagnostics).
    pub(crate) fn node_clicks(&self) -> impl Iterator<Item = std::sync::Arc<dyn ClickNode>> + '_ {
        self.nodes.iter().filter_map(|n| match n {
            ModifierNode::Click(cb) => Some(cb.clone()),
            _ => None,
        })
    }

    /// Interaction source bound to the open node click (used by the press ripple).
    pub fn node_click_interaction(&self) -> Option<MutableInteractionSource> {
        self.node_click().and_then(|n| n.interaction())
    }

    /// Interaction source bound by Clickable (None if absent)
    pub fn clickable_interaction(&self) -> Option<&MutableInteractionSource> {
        self.elements.iter().find_map(|el| {
            if let ModifierElement::Clickable {
                interaction: Some(s),
                ..
            } = el
            {
                Some(s)
            } else {
                None
            }
        })
    }

    /// Interaction source bound by Focusable (None if absent)
    pub fn focusable_interaction(&self) -> Option<&MutableInteractionSource> {
        self.elements.iter().find_map(|el| {
            if let ModifierElement::Focusable {
                interaction: Some(s),
            } = el
            {
                Some(s)
            } else {
                None
            }
        })
    }

    /// Interaction source bound by Hoverable
    pub fn hoverable_interaction(&self) -> Option<&MutableInteractionSource> {
        self.elements.iter().find_map(|el| {
            if let ModifierElement::Hoverable { interaction } = el {
                Some(interaction)
            } else {
                None
            }
        })
    }

    /// Interaction source bound by Ripple (the first Ripple element — in cases like the Switch Handle container,
    /// where the ripple and clickable are on different nodes, press coordinates must be converted to that node's local space)
    pub fn ripple_interaction(&self) -> Option<&MutableInteractionSource> {
        self.elements.iter().find_map(|el| {
            if let ModifierElement::Ripple { source, .. } = el {
                Some(source)
            } else {
                None
            }
        })
    }

    /// Whether a hover interaction is declared (used for hover routing decisions)
    pub fn has_hoverable(&self) -> bool {
        self.elements
            .iter()
            .any(|el| matches!(el, ModifierElement::Hoverable { .. }))
    }

    /// Whether any gesture callback is declared (tap/drag family) — used by app.rs gesture routing decisions.
    /// Only recognizes the TapOn/DragOn enums (PointerNode does not participate — see the PointerNode docs'
    /// P0-1 lesson: including a decorative PointerNode in routing silently steals the outer tap).
    pub fn has_gesture(&self) -> bool {
        self.elements.iter().any(|el| {
            matches!(
                el,
                ModifierElement::TapOnTap { .. }
                    | ModifierElement::TapOnDoubleTap { .. }
                    | ModifierElement::TapOnLongPress { .. }
                    | ModifierElement::TapOnPress { .. }
                    | ModifierElement::DragOnStart { .. }
                    | ModifierElement::DragOnMove { .. }
                    | ModifierElement::DragOnEnd { .. }
                    | ModifierElement::DragOnCancel { .. }
            )
        })
    }

    /// Whether a drag callback is declared (decides whether to enter drag after slop or cancel the tap)
    pub fn has_drag_gesture(&self) -> bool {
        self.elements.iter().any(|el| {
            matches!(
                el,
                ModifierElement::DragOnStart { .. }
                    | ModifierElement::DragOnMove { .. }
                    | ModifierElement::DragOnEnd { .. }
                    | ModifierElement::DragOnCancel { .. }
            )
        })
    }

    /// Whether this node's drag outranks a surrounding scroll container on every axis (a scrollbar
    /// thumb, whose drag is vertical inside a vertical list).
    pub fn drag_preempts_scroll(&self) -> bool {
        self.elements
            .iter()
            .any(|el| matches!(el, ModifierElement::DragPreemptsScroll))
    }

    /// Whether a double-tap callback is declared — decides whether onTap is delayed until the double-tap window ends
    /// (Compose detectTapGestures: when onDoubleTap exists, onTap fires with a delay —
    /// a second press on the same node within the window → cancel; timeout → fire it late)
    pub fn has_double_tap(&self) -> bool {
        self.elements
            .iter()
            .any(|el| matches!(el, ModifierElement::TapOnDoubleTap { .. }))
    }

    pub fn graphics_layer_params(&self) -> Option<GraphicsLayerParams> {
        let mut merged = None;
        for el in self.elements.iter() {
            let ModifierElement::GraphicsLayer { params } = el else {
                continue;
            };
            let next = params.eval();
            if let Some(current) = &mut merged {
                merge_graphics_params(current, next);
            } else {
                merged = Some(next);
            }
        }
        merged
    }

    /// Background blur radius (processed on the fly during rendering, before the node content is drawn)
    pub fn backdrop_blur_radius(&self) -> Option<f32> {
        self.elements.iter().find_map(|el| {
            if let ModifierElement::BackdropBlur { radius } = el {
                Some(radius.eval())
            } else {
                None
            }
        })
    }

    /// Gets the text alignment
    pub fn align(&self) -> Option<crate::text::TextAlign> {
        for el in &self.elements {
            if let ModifierElement::TextContent { align, .. } = el {
                return Some(*align);
            }
        }
        None
    }

    /// Gets the byte length of the text content (Text / RichText)
    pub fn content_len(&self) -> usize {
        for el in &self.elements {
            if let ModifierElement::TextContent { content, .. } = el {
                return content.len();
            }
            if let ModifierElement::RichTextContent { content, .. } = el {
                return content.len();
            }
        }
        0
    }

    /// Position offset (if an Offset modifier is present)
    /// Regular offset (x is mirrored under RTL) — dynamic values are evaluated here (reading State during measure registers a layout dependency)
    pub fn get_offset(&self) -> Option<(f32, f32)> {
        let resolve = |d: &Dimension| -> f32 { d.to_logical_px() };
        for el in &self.elements {
            if let ModifierElement::Offset { x, y } = el {
                return Some((resolve(x), resolve(y)));
            }
        }
        None
    }

    /// Absolute offset (not mirrored under RTL) — dynamic values are evaluated the same as `get_offset`
    pub fn get_absolute_offset(&self) -> Option<(f32, f32)> {
        let resolve = |d: &Dimension| -> f32 { d.to_logical_px() };
        for el in &self.elements {
            if let ModifierElement::AbsoluteOffset { x, y } = el {
                return Some((resolve(x), resolve(y)));
            }
        }
        None
    }
}

// ── Helper methods: category extraction ──

impl Modifier {
    /// Automatically registers the State dependencies referenced by all ModifierElements during the Compose phase.
    /// When adding a new ModifierElement variant that contains State<T>, you must add the corresponding branch in this method.
    ///
    /// SCROLL OFFSETS ARE DELIBERATELY NOT IN HERE. `VerticalScroll` / `HorizontalScroll` used to subscribe
    /// `state.offset` here, which made every scrolled pixel dirty the whole subtree under the modifier —
    /// the page recomposed on each scroll frame for a value that only layout and draw consume (measured on
    /// a four-picker page: compose 3.6-4.2 ms on every scrolling frame, ~0.1 ms once the subscription was
    /// gone). The scroll container reads the offset where it is used: layout applies it as a translate and
    /// the paint pass reads it again, both of which update the frame without re-running composition.
    /// A component that genuinely needs to react in composition (a lazy list choosing its window) reads
    /// `state.offset` in its own `build`, and subscribes itself by doing so.
    pub(crate) fn register_state_deps(&self) {
        // No modifier element subscribes a composition dependency here today; see the doc above for
        // why scroll offsets must stay out.
    }
}
