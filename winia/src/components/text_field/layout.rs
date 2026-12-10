use super::*;

// ═══════════════════════════════════════════════════════════
// TextField — composable widget
// ═══════════════════════════════════════════════════════════

pub(crate) fn text_style_line_height(style: &TextStyle, font_size: f32) -> f32 {
    style
        .line_height
        .map(|height| height.to_logical_px(crate::runtime::density::current_density()))
        .unwrap_or(font_size * 1.4)
}

/// The DISPLAY text under a content range — what the user sees, and therefore what a copy should
/// put on the clipboard. A masked field's `visual_transformation` is display-only, so copying the
/// raw text would hand the secret to every other application.
pub(crate) fn display_slice<'a>(
    display: &'a str,
    mapping: &dyn crate::text::transformation::OffsetMapping,
    start: usize,
    end: usize,
) -> &'a str {
    let ds = mapping.original_to_transformed(start).min(display.len());
    let de = mapping.original_to_transformed(end).min(display.len());
    let ds = display.floor_char_boundary(ds);
    let de = display.floor_char_boundary(de);
    display.get(ds..de).unwrap_or("")
}

pub(crate) fn interpolate_text_style(
    from: &TextStyle,
    to: &TextStyle,
    progress: f32,
    color: crate::graphics::Color,
) -> TextStyle {
    let progress = progress.clamp(0.0, 1.0);
    let from_size = from
        .font_size
        .unwrap_or(16.0.into())
        .to_logical_px(crate::runtime::density::current_density());
    let to_size = to
        .font_size
        .unwrap_or(12.0.into())
        .to_logical_px(crate::runtime::density::current_density());
    let font_size = from_size + (to_size - from_size) * progress;
    let from_line_height = text_style_line_height(from, from_size);
    let to_line_height = text_style_line_height(to, to_size);
    let line_height = from_line_height + (to_line_height - from_line_height) * progress;
    // Letter spacing interpolates in RESOLVED pixels: an `Em` value depends on the size, which is
    // itself interpolating here, so keeping the unit would interpolate a moving base.
    let density = crate::runtime::density::current_density();
    let resolve = |u: crate::unit::TextUnit| match u {
        crate::unit::TextUnit::Em(em) => font_size * em,
        other => other.to_logical_px(density),
    };
    let from_spacing = from.letter_spacing.map(resolve).unwrap_or(0.0);
    let to_spacing = to.letter_spacing.map(resolve).unwrap_or(0.0);

    TextStyle::new()
        .font_size(font_size)
        .line_height(line_height)
        .letter_spacing(from_spacing + (to_spacing - from_spacing) * progress)
        .font_weight(if progress < 0.5 {
            from.font_weight.unwrap_or_default()
        } else {
            to.font_weight.unwrap_or_default()
        })
        .font_style(if progress < 0.5 {
            from.font_style.unwrap_or_default()
        } else {
            to.font_style.unwrap_or_default()
        })
        .color(color)
}

/// TextField container layout policy — child nodes positioned by role (M3 specs):
/// leading(12dp from left, vertically centered) | label(floating top / expanded at the input slot, progress-interpolated)
/// | placeholder/prefix(before the input) | input(remaining width) | suffix(after the input)
/// | trailing(12dp from right, centered). The gap between icon and text is 16dp.
#[derive(Debug)]
pub(crate) struct TextFieldLayout {
    /// Label floating animation progress (0 = expanded / 1 = floating) — peeked and registered
    /// as a layout_dep during measure; the position is remeasured every animation frame
    pub(crate) label_progress: crate::runtime::state::State<f32>,
    /// Container visual variant (determines the floating label's anchor — M3 specs):
    /// - Filled: the label top sits 8dp into the container (floating band 8..24, centre 16)
    /// - Outlined: the label centre straddles the border line (container top 0)
    pub(crate) variant: Option<TextFieldVariant>,
    /// `Inside` keeps the minimized label in the container's top band instead of the border cutout.
    pub(crate) label_position: TextFieldLabelPosition,
    /// Container padding (M3 specs: icons are vertically centred in the **container** (56dp) — the content
    /// area top is pad_top — the icon anchor = the container centre)
    pub(crate) pad_top: f32,
    pub(crate) pad_bottom: f32,
    /// Supporting strip height (4 + body_small line height — the container min_height includes it; centring derivations must subtract it)
    pub(crate) supporting_h: f32,
    /// Input text line height (px) — used for the empty-text input child's minimum size.
    pub(crate) line_height: f32,
    /// The direction the field lays out in. Placements are computed in start-space (x measured from
    /// the start edge) and mirrored once at the end, so every slot — icons, affixes, the input, the
    /// floating label — follows without a per-site branch.
    pub(crate) direction: crate::layout::LayoutDirection,
    /// Hoisted vertical scroll state (multiline fields): when present and the height is bounded,
    /// the input box clamps to the viewport instead of growing the container; paint and hit
    /// testing window the full paragraph by the stored offset.
    pub(crate) vertical_scroll: Option<super::scroll_state::TextFieldScrollState>,
}

/// Content area height derivation (for the centring anchors of label/icons):
/// - Finite constraint height (non-scrolling container) → use it directly
/// - Inside a scrolling container the constraint height = f32::MAX → use the constraint min height (the modifier layer's
///   min_height after the padding offset = **content area + supporting** min height —
///   ⚠ it includes supporting (4+16=20), which must be subtracted; an empty field's input node measures 0 high
///   (empty-text paragraph), so falling back to input_size.height would compute a negative centre
/// - Multiline: when input_size.height exceeds the min_height floor (24), use the input height —
///   otherwise the label/icon centring anchor stays at the single-line height and, once the container grows, icons/the expanded label do
///   not follow the centre downward
/// - Fallback input area height
/// The content height the field's slots centre in: the field's OWN box, not the room its parent happens to
/// have.
///
/// It used to return `constraints.max_height` whenever that was finite, which centres a slot in the SPACE
/// ABOVE the field instead of in the field — a trailing icon landed 88px into a 56px-tall field (measured:
/// slot `(260, 391, 13, 19)` against field `(16, 303, 280, 56)`), and only looked right where the parent
/// handed out an unbounded height (a scrolling column, which is every demo).
///
/// `constrain_height` honours a tight parent as well, so a fixed-height field (a 40dp pill) still centres
/// its slots in 40.
/// The colour spec for the field's focus transition: M3's `FastEffects` spring (1.0 / 3800), which is
/// what `TextFieldDefaults` passes to `animateColorAsState` (`material3/TextFieldDefaults.kt:246-248`
/// for the filled style, `:1068-1070` for the outlined one) instead of a 100 ms tween.
///
/// Recorded deviation: Compose animates `colors.containerColor(enabled, isError, focused)` there —
/// the CONTAINER. winia resolves the per-state fill statically (`TextFieldColors::container_color`)
/// and animates the indicator/border colour instead, so the spring matches while the animated
/// object does not (`indicator_color` is not animated by M3). Named so the token is assertable.
pub(crate) fn text_field_colour_spec() -> crate::animation::SpringSpec {
    crate::animation::SpringSpec::effects_fast()
}

pub(crate) fn text_field_content_height(
    constraints: &crate::layout::Constraints,
    supporting_h: f32,
    input_height: f32,
) -> f32 {
    constraints.constrain_height(input_height + supporting_h)
}

impl TextFieldLayout {
    pub(crate) fn new(
        label_progress: crate::runtime::state::State<f32>,
        variant: Option<TextFieldVariant>,
        label_position: TextFieldLabelPosition,
        pad_top: f32,
        pad_bottom: f32,
        supporting_h: f32,
        line_height: f32,
        direction: crate::layout::LayoutDirection,
        vertical_scroll: Option<super::scroll_state::TextFieldScrollState>,
    ) -> Self {
        Self {
            label_progress,
            variant,
            label_position,
            pad_top,
            pad_bottom,
            supporting_h,
            line_height,
            direction,
            vertical_scroll,
        }
    }
}

impl crate::layout::MeasurePolicy for TextFieldLayout {
    fn measure(
        &self,
        nodes: &mut Vec<crate::layout::node::LayoutNode>,
        policies: &[Box<dyn crate::layout::MeasurePolicy>],
        children: &[usize],
        constraints: crate::layout::Constraints,
    ) -> (crate::unit::Size, Vec<crate::layout::Placement>) {
        use crate::layout::node::measure_node;
        use crate::modifier::ModifierElement;
        let role_of = |idx: usize| -> TextFieldSlotRole {
            nodes[idx]
                .modifier
                .elements()
                .iter()
                .find_map(|el| {
                    if let ModifierElement::TextFieldSlot { role } = el {
                        Some(*role)
                    } else {
                        None
                    }
                })
                .unwrap_or(TextFieldSlotRole::Input)
        };
        let roles: Vec<TextFieldSlotRole> = children.iter().map(|&c| role_of(c)).collect();
        let icon_c = crate::layout::Constraints::fixed(24.0, 24.0);
        let text_c = |max_w: f32| crate::layout::Constraints::new(0.0, max_w.max(0.0), 0.0, 30.0);
        // Round 1: leading/trailing (icons) + prefix/suffix (text) — their widths
        // determine the input's remaining space
        let (mut leading_w, mut trailing_w) = (0.0f32, 0.0f32);
        let (mut prefix_w, mut suffix_w) = (0.0f32, 0.0f32);
        let mut placements: Vec<crate::layout::Placement> = Vec::new();
        for (i, &c) in children.iter().enumerate() {
            match roles[i] {
                TextFieldSlotRole::Leading => {
                    let (s, _) = measure_node(nodes, policies, c, icon_c);
                    leading_w = s.width;
                    // Flush with the content area's left edge (the container's left padding 12 gives the M3 12dp icon inset)
                    placements.push(crate::layout::Placement {
                        size: s,
                        position: crate::unit::Offset::new(0.0, 0.0),
                    });
                }
                TextFieldSlotRole::Trailing => {
                    let (s, _) = measure_node(nodes, policies, c, icon_c);
                    trailing_w = s.width;
                    placements.push(crate::layout::Placement {
                        size: s,
                        position: crate::unit::Offset::new(0.0, 0.0),
                    });
                }
                TextFieldSlotRole::Prefix => {
                    let (s, _) = measure_node(nodes, policies, c, text_c(constraints.max_width));
                    prefix_w = s.width;
                    placements.push(crate::layout::Placement {
                        size: s,
                        position: crate::unit::Offset::new(0.0, 0.0),
                    });
                }
                TextFieldSlotRole::Suffix => {
                    let (s, _) = measure_node(nodes, policies, c, text_c(constraints.max_width));
                    suffix_w = s.width;
                    placements.push(crate::layout::Placement {
                        size: s,
                        position: crate::unit::Offset::new(0.0, 0.0),
                    });
                }
                TextFieldSlotRole::Supporting => {
                    // Composable supporting content: any height (the strip is 4 + this).
                    let (s, _) = measure_node(
                        nodes,
                        policies,
                        c,
                        crate::layout::Constraints::new(
                            0.0,
                            constraints.max_width.max(0.0),
                            0.0,
                            f32::INFINITY,
                        ),
                    );
                    placements.push(crate::layout::Placement {
                        size: s,
                        position: crate::unit::Offset::new(0.0, 0.0),
                    });
                }
                _ => placements.push(crate::layout::Placement {
                    size: crate::unit::Size::ZERO,
                    position: crate::unit::Offset::new(0.0, 0.0),
                }),
            }
        }
        // The strip height reserved below the container: composable supporting content
        // contributes its MEASURED height + the 4 dp gap; the string form uses the build-time
        // estimate carried in `self.supporting_h`.
        let supporting_h = children
            .iter()
            .zip(roles.iter())
            .zip(placements.iter())
            .find_map(|((_, role), placement)| {
                (*role == TextFieldSlotRole::Supporting).then_some(4.0 + placement.size.height)
            })
            .unwrap_or(self.supporting_h);
        // Round 2: input — remaining width = **the container's actual width** (constraints.max_width is
        // the available-space ceiling — the container's final width = the min_width floor (e.g. 280), not the max (e.g.
        // 380) — positioning right-aligned elements with the max would overflow (suffix/trailing drawn outside the container).
        // M3 spacing (from TextFieldImpl.kt):
        // - PrefixSuffixTextPadding = 2dp: prefix↔input, input↔suffix
        // - gap after leading = 4dp (startPadding = 16 - iconPadding(12))
        // - suffix right edge = trailing left edge (no gap)
        // - leading/trailing vertically centred in the container; prefix/suffix share the input text's position
        let left = if leading_w > 0.0 {
            leading_w + 4.0
        } else {
            0.0
        };
        let right = if trailing_w > 0.0 { trailing_w } else { 0.0 };
        const AFFIX_GAP: f32 = 2.0; // PrefixSuffixTextPadding
        // Container width: start from the min_width floor — recalculated from content after measuring the input (an overlong
        // input widens the container). ⚠ circular dependency: measuring the input needs input_w → start from min
        let width = constraints.min_width;
        let input_w = (width - left - prefix_w - AFFIX_GAP - suffix_w - right).max(0.0);
        let mut input_size = crate::unit::Size::ZERO;
        let mut input_pos_x = 0.0f32;
        for (i, &c) in children.iter().enumerate() {
            if roles[i] == TextFieldSlotRole::Input {
                // A hoisted vertical scroll state makes the field a viewport: measure into the
                // bounded height (the paragraph stays full-height; paint/hit-testing window it).
                // Unbounded height keeps the grow behavior.
                let input_max_lines = nodes[c].modifier.elements().iter().find_map(|el| {
                    match el {
                        crate::modifier::ModifierElement::TextContent { max_lines, .. } => {
                            Some(*max_lines)
                        }
                        _ => None,
                    }
                });
                let mut viewport_h: Option<f32> = None;
                if self.vertical_scroll.is_some() {
                    if constraints.max_height.is_finite() {
                        viewport_h =
                            Some((constraints.max_height - self.supporting_h).max(self.line_height));
                    }
                    if let Some(lines) = input_max_lines.filter(|n| *n < usize::MAX) {
                        let by_lines = lines as f32 * self.line_height;
                        viewport_h = Some(viewport_h.map_or(by_lines, |v| v.min(by_lines)));
                    }
                }
                let (s, _) = measure_node(
                    nodes,
                    policies,
                    c,
                    crate::layout::Constraints::new(
                        0.0,
                        input_w,
                        0.0,
                        viewport_h.unwrap_or(constraints.max_height),
                    ),
                );
                // ⚠ an empty-text paragraph measures 0×0 → the input node's size is 0 → render_pass1
                // `w<=0 || h<=0 return` → the caret is not drawn (a focused empty field has no caret).
                // Force a minimum size: height ≥ the token line height, width ≥ 1 (lets rendering in and
                // draws the caret at the content start).
                let line_h = self.line_height;
                let s = crate::unit::Size::new(
                    if s.width < 1.0 { 1.0 } else { s.width },
                    if s.height < line_h { line_h } else { s.height },
                );
                let s = match viewport_h {
                    Some(viewport) => crate::unit::Size::new(s.width, s.height.min(viewport)),
                    None => s,
                };
                input_size = s;
                // 2dp between prefix and input (PrefixSuffixTextPadding)
                input_pos_x = left + prefix_w + AFFIX_GAP;
                // Bare no_container fields: container height == input height (see final
                // size below), so input y=0 is already centered. (Variants: M3 lower
                // text zone semantics, also y=0.)
                let input_y = 0.0;
                placements[i] = crate::layout::Placement {
                    size: s,
                    position: crate::unit::Offset::new(input_pos_x, input_y),
                };
                break;
            }
        }
        // Round 3: label/placeholder measurement + all positioning
        let progress = self.label_progress.peek();
        // Bare-field content height: measured children max (NOT the constraint max —
        // loose parents hand down screen-sized maxes). Variants keep the
        // constraint-derived center (usually tight, M3 zone semantics).
        let bare_content_h = if self.variant.is_none() {
            let mut m = input_size.height;
            for p in placements.iter() {
                m = m.max(p.size.height);
            }
            // Policy constraints are already padding-stripped (content-area space):
            // do NOT subtract pad again (that double-counts and top-aligns).
            // Collapsed pill: min 40 → center in 40; expanded loose: min 0 → wrap.
            m.max(constraints.min_height.max(0.0))
        } else {
            0.0 // unused for variants
        };
        for (i, &c) in children.iter().enumerate() {
            match roles[i] {
                TextFieldSlotRole::Label => {
                    let (s, _) = measure_node(nodes, policies, c, text_c(constraints.max_width));
                    // Expanded: **vertically centred in the container** (M3 specs: Label alignment
                    // (unpopulated) = vertically centered — the container centre; in the source
                    // startY = CenterVertically.align(label.height, height));
                    // Floating: **above** the content area top — anchor by variant:
                    // - Filled: label top aligned to 8dp into the container (content top 24 → offset -16)
                    // - Outlined: label centre straddles the border line (top aligned to container -8 → offset -24)
                    // ⚠ the policy receives constraints already stripped of padding — the content area top is
                    // the container's padding boundary
                    // The RESTING label is centred in the PAINTED CONTAINER (M3's
                    // `CenterVertically.align(label.height, height)`), not in the padded content area:
                    // that area starts 24 dp down in a filled field with a label, which put the label
                    // 8 dp below the container's centre. The policy's constraints are deflated by the
                    // padding, so both are added back here: the box being centred is the whole 56 dp.
                    let container_h =
                        (constraints.min_height - supporting_h + self.pad_top + self.pad_bottom)
                            .max(input_size.height + self.pad_top + self.pad_bottom);
                    let expanded_y = (container_h - s.height) / 2.0 - self.pad_top;
                    // The floating anchor is a CONTAINER-space constant in M3: the filled label's
                    // centre sits 16 into the container, the attached outlined label's centre on the
                    // border, and the Inside label's top on the border. The policy works in content
                    // space (the padding step's coordinates), so subtract the content top (pad_top)
                    // instead of baking the default 8/16 gaps in — those constants moved the label
                    // down when content_padding changed the top inset.
                    let float_y = match self.variant {
                        Some(TextFieldVariant::Filled) => 16.0 - s.height / 2.0 - self.pad_top,
                        Some(TextFieldVariant::Outlined) => {
                            if self.label_position.is_inside() {
                                -self.pad_top
                            } else {
                                -(s.height / 2.0) - self.pad_top
                            }
                        }
                        None => -(s.height / 2.0),
                    };
                    let y = expanded_y + (float_y - expanded_y) * progress;
                    // Only the OUTLINED label moves sideways: M3 floats it into the border cutout at the
                    // container's content start, so a field with a leading icon slides it left while it
                    // rises. Filled and bare fields keep the label at the input text's start — sliding it
                    // to the content start would drop it on top of the leading icon (the floating band is
                    // 8..24 while the icon is centred at 16..40). The x interpolates on the same curve as
                    // y, otherwise the label rises in place and jumps sideways at the end.
                    // Only the ATTACHED outlined label aims at the content start: it has a cutout to
                    // sit in. An Inside label has no gap, so it keeps the input x (like a filled
                    // label) and avoids sliding onto a leading icon.
                    let outlined_cutout = self.variant == Some(TextFieldVariant::Outlined)
                        && matches!(self.label_position, TextFieldLabelPosition::Attached { .. });
                    // Start-space (mirrored once at the end for RTL): the text box runs from the
                    // input start to the trailing edge; the expanded/minimized alignments place
                    // the label in it. An attached (cutout) label aligns within the same box
                    // from the content start, so its border gap follows it.
                    let box_end = constraints.max_width - right;
                    let align_x = |align: crate::layout::Alignment| match align {
                        crate::layout::Alignment::End => box_end - s.width,
                        crate::layout::Alignment::Center => {
                            input_pos_x + (box_end - input_pos_x - s.width) / 2.0
                        }
                        _ => input_pos_x,
                    };
                    let expanded_x = align_x(self.label_position.expanded_alignment());
                    let floated_x = if outlined_cutout {
                        match self.label_position.minimized_alignment() {
                            crate::layout::Alignment::Center => (box_end - s.width) / 2.0,
                            crate::layout::Alignment::End => box_end - s.width,
                            _ => 0.0,
                        }
                    } else {
                        align_x(self.label_position.minimized_alignment())
                    };
                    let label_x = expanded_x + (floated_x - expanded_x) * progress;
                    placements[i] = crate::layout::Placement {
                        size: s,
                        position: crate::unit::Offset::new(label_x, y),
                    };
                }
                TextFieldSlotRole::Placeholder => {
                    let (s, _) = measure_node(nodes, policies, c, text_c(constraints.max_width));
                    // Bare fields: center in measured content height (see above).
                    // Variants: content top (M3 zone semantics).
                    let ph_y = if self.variant.is_none() {
                        ((bare_content_h - s.height) / 2.0).max(0.0)
                    } else {
                        0.0
                    };
                    placements[i] = crate::layout::Placement {
                        size: s,
                        position: crate::unit::Offset::new(input_pos_x, ph_y),
                    };
                }
                TextFieldSlotRole::Leading => {
                    // Bare fields: center in measured content height (constraint max is
                    // screen-sized under loose parents).
                    // Variants: center in container (constraint-derived, usually tight).
                    if self.variant.is_none() {
                        placements[i].position = crate::unit::Offset::new(
                            0.0,
                            ((bare_content_h - placements[i].size.height) / 2.0).max(0.0),
                        );
                        continue;
                    }
                    // Vertically centred in the CONTAINER (M3's icon alignment), never in the input
                    // line: filled puts the text lower, which dragged the icon down with it. The
                    // policy's constraints are deflated by the padding and still carry the supporting
                    // strip in their minimum, so both are removed before halving.
                    let content_h = (constraints.min_height - supporting_h).max(input_size.height);
                    let container_center = (content_h + self.pad_bottom - self.pad_top) / 2.0;
                    placements[i].position = crate::unit::Offset::new(
                        0.0,
                        container_center - placements[i].size.height / 2.0,
                    );
                }
                TextFieldSlotRole::Trailing => {
                    // Bare fields: same measured-height centering as Leading above.
                    if self.variant.is_none() {
                        placements[i].position = crate::unit::Offset::new(
                            (width - placements[i].size.width).max(0.0),
                            ((bare_content_h - placements[i].size.height) / 2.0).max(0.0),
                        );
                        continue;
                    }
                    let content_h = (constraints.min_height - supporting_h).max(input_size.height);
                    let container_center = (content_h + self.pad_bottom - self.pad_top) / 2.0;
                    placements[i].position = crate::unit::Offset::new(
                        (width - placements[i].size.width).max(0.0),
                        container_center - placements[i].size.height / 2.0,
                    );
                }
                TextFieldSlotRole::Prefix => {
                    // Bare: center in measured content (input itself centered).
                    // Variants: with input text same vertical position.
                    if self.variant.is_none() {
                        placements[i].position = crate::unit::Offset::new(
                            left,
                            ((bare_content_h - placements[i].size.height) / 2.0).max(0.0),
                        );
                    } else {
                        placements[i].position = crate::unit::Offset::new(
                            left,
                            (input_size.height - placements[i].size.height).max(0.0) / 2.0,
                        );
                    }
                }
                TextFieldSlotRole::Suffix => {
                    if self.variant.is_none() {
                        placements[i].position = crate::unit::Offset::new(
                            (width - right - placements[i].size.width).max(0.0),
                            ((bare_content_h - placements[i].size.height) / 2.0).max(0.0),
                        );
                    } else {
                        // M3: suffix right edge = trailing left edge (no gap); the gap to the input text
                        // is 2dp (PrefixSuffixTextPadding — reserved from input_w)
                        placements[i].position = crate::unit::Offset::new(
                            (width - right - placements[i].size.width).max(0.0),
                            (input_size.height - placements[i].size.height).max(0.0) / 2.0,
                        );
                    }
                }
                TextFieldSlotRole::Input => {
                    if self.variant.is_none() {
                        placements[i].position = crate::unit::Offset::new(
                            input_pos_x,
                            ((bare_content_h - placements[i].size.height) / 2.0).max(0.0),
                        );
                    }
                }
                TextFieldSlotRole::Supporting => {
                    // 4 dp below the container bottom, aligned with the input text start. In
                    // content space the container bottom sits at content_h + pad_bottom (the
                    // same geometry label/icon centring uses); omitting the pad term overlaps
                    // the border by pad_bottom (found in the demo, 2026-12-10).
                    let content_h = (constraints.min_height - supporting_h).max(input_size.height);
                    placements[i].position =
                        crate::unit::Offset::new(input_pos_x, content_h + self.pad_bottom + 4.0);
                }
            }
        }
        let _ = progress;
        // Container size: width = content (input + affixes + gap + icon area) clamped by the constraints (min_width
        // 280 floor — overlong input widens it); height = input height + the supporting strip.
        // ⚠ supporting always sits outside the input content area (the renderer draws it 4dp below the container bottom, and
        // container_rect = node height - supporting_h) — the measure height must include
        // supporting_h, otherwise with multiline wrapping (input height exceeding the min_height floor)
        // the node's total height is missing the 20px supporting strip → the indicator/border moves up → it crosses the last text line
        let width = constraints
            .constrain_width(input_size.width + left + prefix_w + AFFIX_GAP + suffix_w + right);
        let height = constraints.constrain_height(input_size.height + supporting_h);
        // RTL: mirror every placement once against the final content width — the one place the
        // direction is applied, so the slots above stay written in start-space.
        if self.direction == crate::layout::LayoutDirection::Rtl {
            for placement in &mut placements {
                placement.position.x = width - placement.position.x - placement.size.width;
            }
        }
        (crate::unit::Size::new(width, height), placements)
    }

    fn place(
        &self,
        nodes: &mut Vec<crate::layout::node::LayoutNode>,
        children: &[usize],
        placements: &[crate::layout::Placement],
    ) {
        for (i, &c) in children.iter().enumerate() {
            if let Some(p) = placements.get(i) {
                nodes[c].position = p.position;
                nodes[c].measured_size = p.size;
            }
        }
    }
}
