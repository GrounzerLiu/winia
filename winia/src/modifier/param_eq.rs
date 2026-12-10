use super::*;

// ── Parameter equality, which decides Skip ──

impl Modifier {
    /// Parameter equality, as `start_restartable_group` uses it to decide Skip.
    ///
    /// Elements that CAN be compared (numbers, enums, strings, colours) are compared exactly.
    /// Elements built around a CLOSURE (background colours, click callbacks, graphic-layer dynamics,
    /// scroll state, rich-text styles) are treated as equal: a closure is rebuilt every time and
    /// cannot be compared, and comparing it would break Skip outright — a list row would never skip.
    ///
    /// The effect: a changed NUMERIC parameter (width, padding, colour, …) is unequal, so the group
    /// re-enters and its content reruns; a rebuilt closure is equal, so the group skips. A
    /// `Dimension::Dynamic` is equal too — layout depends on it and re-measures every frame anyway,
    /// so there is nothing to re-enter for.
    pub(crate) fn param_eq(&self, other: &Modifier) -> bool {
        if self.elements.len() != other.elements.len() {
            return false;
        }
        // The node track compares `node_key` sequences: a parameter change makes a new key, which
        // re-enters the group.
        if self.nodes.len() != other.nodes.len() {
            return false;
        }
        if self
            .nodes
            .iter()
            .zip(&other.nodes)
            .any(|(a, b)| node_key_of(a) != node_key_of(b))
        {
            return false;
        }
        self.elements
            .iter()
            .zip(&other.elements)
            .all(|(a, b)| element_param_eq(a, b))
    }
}

fn element_param_eq(a: &ModifierElement, b: &ModifierElement) -> bool {
    use ModifierElement::*;
    match (a, b) {
        (
            Size {
                width: aw,
                height: ah,
            },
            Size {
                width: bw,
                height: bh,
            },
        ) => size_value_eq(aw, bw) && size_value_eq(ah, bh),
        (MinWidth { value: av }, MinWidth { value: bv }) => dimension_eq(av, bv),
        (MinHeight { value: av }, MinHeight { value: bv }) => dimension_eq(av, bv),
        (MaxWidth { value: av }, MaxWidth { value: bv }) => dimension_eq(av, bv),
        (MaxHeight { value: av }, MaxHeight { value: bv }) => dimension_eq(av, bv),
        (
            WindowInsetsPadding {
                kind: ak,
                controller: ac,
            },
            WindowInsetsPadding {
                kind: bk,
                controller: bc,
            },
        ) => ak == bk && ac.same(bc),
        (
            ConsumeWindowInsets {
                kind: ak,
                controller: ac,
            },
            ConsumeWindowInsets {
                kind: bk,
                controller: bc,
            },
        ) => ak == bk && ac.same(bc),
        (
            WindowInsetsSize {
                kind: ak,
                controller: ac,
                side: as_,
            },
            WindowInsetsSize {
                kind: bk,
                controller: bc,
                side: bs,
            },
        ) => ak == bk && ac.same(bc) && as_ == bs,
        (
            PaddingSides {
                start: as_,
                top: at,
                end: ae,
                bottom: ab,
            },
            PaddingSides {
                start: bs,
                top: bt,
                end: be,
                bottom: bb,
            },
        ) => {
            dimension_eq(as_, bs)
                && dimension_eq(at, bt)
                && dimension_eq(ae, be)
                && dimension_eq(ab, bb)
        }
        (FillMaxWidth { fraction: af }, FillMaxWidth { fraction: bf }) => af == bf,
        (FillMaxHeight { fraction: af }, FillMaxHeight { fraction: bf }) => af == bf,
        (FillMaxSize { fraction: af }, FillMaxSize { fraction: bf }) => af == bf,
        (
            SizeIn {
                min_width: amw,
                min_height: amh,
                max_width: axw,
                max_height: axh,
                enforce_incoming: ae,
            },
            SizeIn {
                min_width: bmw,
                min_height: bmh,
                max_width: bxw,
                max_height: bxh,
                enforce_incoming: be,
            },
        ) => {
            opt_dimension_eq(amw, bmw)
                && opt_dimension_eq(amh, bmh)
                && opt_dimension_eq(axw, bxw)
                && opt_dimension_eq(axh, bxh)
                && ae == be
        }
        (
            DefaultMinSize {
                min_width: amw,
                min_height: amh,
            },
            DefaultMinSize {
                min_width: bmw,
                min_height: bmh,
            },
        ) => opt_dimension_eq(amw, bmw) && opt_dimension_eq(amh, bmh),
        (
            WrapContent {
                width: aw,
                height: ah,
                align: aa,
                unbounded: au,
            },
            WrapContent {
                width: bw,
                height: bh,
                align: ba,
                unbounded: bu,
            },
        ) => aw == bw && ah == bh && aa == ba && au == bu,
        (Offset { x: ax, y: ay }, Offset { x: bx, y: by }) => {
            dimension_eq(ax, bx) && dimension_eq(ay, by)
        }
        (AbsoluteOffset { x: ax, y: ay }, AbsoluteOffset { x: bx, y: by }) => {
            dimension_eq(ax, bx) && dimension_eq(ay, by)
        }
        (AlignSelf { alignment: aa }, AlignSelf { alignment: ba }) => aa == ba,
        (ContentAlignSelf { alignment: aa }, ContentAlignSelf { alignment: ba }) => aa == ba,
        (MatchParentSize, MatchParentSize) => true,
        (Visible { visible: a }, Visible { visible: b }) => a == b,
        (FlexItem(a), FlexItem(b)) => a == b,
        (GridItemArea { area_id: a }, GridItemArea { area_id: b }) => a == b,
        (
            GridItem {
                column_span: ac,
                row_span: ar,
                alignment: aa,
            },
            GridItem {
                column_span: bc,
                row_span: br,
                alignment: ba,
            },
        ) => ac == bc && ar == br && aa == ba,
        (AlignBy { line: a }, AlignBy { line: b }) => a == b,
        (FillMaxRowHeight { fraction: a }, FillMaxRowHeight { fraction: b }) => a == b,
        (FillMaxColumnWidth { fraction: a }, FillMaxColumnWidth { fraction: b }) => a == b,
        (
            LayoutWeight {
                weight: aw,
                fill: af,
            },
            LayoutWeight {
                weight: bw,
                fill: bf,
            },
        ) => aw == bw && af == bf,
        (
            AspectRatio {
                ratio: ar,
                match_height_first: am,
            },
            AspectRatio {
                ratio: br,
                match_height_first: bm,
            },
        ) => ar == br && am == bm,
        (
            RequiredSize {
                width: aw,
                height: ah,
            },
            RequiredSize {
                width: bw,
                height: bh,
            },
        ) => opt_size_value_eq(aw, bw) && opt_size_value_eq(ah, bh),
        (TestTag { tag: at }, TestTag { tag: bt }) => at == bt,
        // Same rule as the colour background: a dynamic brush is a parameter, a changed STATIC brush
        // re-enters (otherwise the node keeps painting the old gradient), and the shape is part of it.
        (
            BackgroundBrush {
                brush: abrush,
                shape: ashape,
            },
            BackgroundBrush {
                brush: bbrush,
                shape: bshape,
            },
        ) => abrush.same_parameter(bbrush) && ashape.same_parameter(bshape),
        // Semantics carries visible state (a tab's selection): a change must re-enter the node.
        (Semantics(a), Semantics(b)) => a == b,
        (ClearAndSetSemantics(a), ClearAndSetSemantics(b)) => a == b,
        // A focus group is a flag; the changed-focus callback is rebuilt every composition (same rule
        // as the other observation callbacks).
        (FocusGroup, FocusGroup) | (FocusRestorer, FocusRestorer) => true,
        (FocusProperties(a), FocusProperties(b)) => a == b,
        (OnFocusChanged { .. }, OnFocusChanged { .. }) => true,
        (LayoutDirection(ad), LayoutDirection(bd)) => ad == bd,
        (ZIndex(az), ZIndex(bz)) => az == bz,
        // Shared-element marker: only scope + key + kind decide Skip. `z_index`
        // is re-read from the arena marker every poll, and everything else
        // (bounds/transform/render_in_overlay) either rides flight progress or
        // is sampled at resolve — none of them forces Enter.
        (
            SharedTransition {
                scope_id: a_id,
                key: a_key,
                kind: a_kind,
                ..
            },
            SharedTransition {
                scope_id: b_id,
                key: b_key,
                kind: b_kind,
                ..
            },
        ) => a_id == b_id && a_key == b_key && a_kind == b_kind,
        // Overlay marker: scope or z changing must rebuild the node, because the
        // coordinator reads the value from this modifier in the arena.
        (
            SharedScopeOverlay {
                scope_id: a_id,
                z_index: a_z,
            },
            SharedScopeOverlay {
                scope_id: b_id,
                z_index: b_z,
            },
        ) => a_id == b_id && a_z == b_z,
        (
            Shadow {
                params: ap,
                shape: as_,
                clip: ac,
            },
            Shadow {
                params: bp,
                shape: bs,
                clip: bc,
            },
        ) => ap.same_parameter(bp) && as_.same_parameter(bs) && ac == bc,
        // A dynamic colour is a parameter (it is read at paint time); a static one that CHANGES has to
        // re-enter, or the node keeps painting the old colour.
        (
            Background {
                color: ac,
                shape: as_,
            },
            Background {
                color: bc,
                shape: bs,
            },
        ) => ac.same_parameter(bc) && as_.same_parameter(bs),
        // The colour is a carrier too: a changed STATIC colour re-enters, a dynamic one is a
        // parameter read at paint.
        (
            Border {
                width: aw,
                color: ac,
                shape: as_,
            },
            Border {
                width: bw,
                color: bc,
                shape: bs,
            },
        ) => dimension_eq(aw, bw) && ac.same_parameter(bc) && as_.same_parameter(bs),
        (Clip { shape: as_ }, Clip { shape: bs }) => as_.same_parameter(bs),
        (Blur { radius: ar }, Blur { radius: br }) => ar.same_parameter(br),
        (BackdropBlur { radius: ar }, BackdropBlur { radius: br }) => ar.same_parameter(br),
        (
            TextContent {
                content: ac,
                font_size: af,
                color: acol,
                font_weight: afw,
                font_style: afs,
                max_lines: am,
                align: aa,
                overflow: ao,
                soft_wrap: asw,
                letter_spacing: als,
                line_height: alh,
                min_lines: amin,
                underline: au,
                line_through: alt,
                font_family: afam,
                on_text_layout: aotl,
                auto_size: aauto,
            },
            TextContent {
                content: bc,
                font_size: bf,
                color: bcol,
                font_weight: bfw,
                font_style: bfs,
                max_lines: bm,
                align: ba,
                overflow: bo,
                soft_wrap: bsw,
                letter_spacing: bls,
                line_height: blh,
                min_lines: bmin,
                underline: bu,
                line_through: blt,
                font_family: bfam,
                on_text_layout: botl,
                auto_size: bauto,
            },
        ) => {
            ac == bc && af == bf && acol == bcol && afw == bfw && afs == bfs && am == bm && aa == ba && ao == bo && asw == bsw && als == bls && alh == blh
                && amin == bmin && au == bu && alt == blt && afam == bfam
                // Compose's `autoSize`: a changed fit window must re-search.
                && aauto == bauto
                // The callback is compared by IDENTITY: a rebuild produces a new closure, which is a
                // changed parameter, so the leaf re-enters and always calls the latest one.
                && match (aotl, botl) {
                    (None, None) => true,
                    (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                    _ => false,
                }
        }
        // The richer layout sink: identity, like the plain one. A rebuild produces a new closure.
        (TextLayoutCallback { callback: a }, TextLayoutCallback { callback: b }) => {
            std::sync::Arc::ptr_eq(a, b)
        }
        // Paint-only text extras: a shadow or a feature string changes the shaped paragraph, so a
        // difference has to re-enter the leaf.
        (
            TextPaint {
                shadow: ash,
                font_feature_settings: afs,
                draw_style: ads,
                brush: abr,
                transform: atr,
                line_height_style: alh,
            },
            TextPaint {
                shadow: bsh,
                font_feature_settings: bfs,
                draw_style: bds,
                brush: bbr,
                transform: btr,
                line_height_style: blh,
            },
        ) => ash == bsh && afs == bfs && ads == bds && abr == bbr && atr == btr && alh == blh,
        // Rich text: compare the content and the drawable count; the style ranges are rebuilt on
        // every build, so they are not compared here (the resolved spans are, further down).
        (
            RichTextContent {
                content: ac,
                drawables: ad,
                drawable_ranges: ar,
                align: aal,
                max_lines: aml,
                overflow: aov,
                soft_wrap: asw,
                line_height: alh,
                min_lines: amin,
                spans: aspans,
                line_height_style: alhs,
                ..
            },
            RichTextContent {
                content: bc,
                drawables: bd,
                drawable_ranges: br,
                align: bal,
                max_lines: bml,
                overflow: bov,
                soft_wrap: bsw,
                line_height: blh,
                min_lines: bmin,
                spans: bspans,
                line_height_style: blhs,
                ..
            },
        ) => {
            // Every paragraph parameter takes part: a changed `max_lines` or `overflow` has to
            // re-measure just like a changed `content` does. Before this, only content, the
            // drawable count and the ranges were compared.
            //
            // The resolved spans take part too (T-3's M-8): a rebuild that only flips `.bold(..)`
            // produces an equal payload otherwise, and the leaf then never re-measures — measured
            // before: toggling bold left both the payload's weight and the cached paragraph's
            // fonts and width unchanged.
            ac == bc
                && ad.len() == bd.len()
                && ar == br
                && aspans == bspans
                && aal == bal
                && aml == bml
                && aov == bov
                && asw == bsw
                && alh == blh
                && amin == bmin
                && alhs == blhs
        }
        // A click: the interaction source's identity takes part, because a new source has to be
        // captured by re-entering the content. The callback itself is treated as equal.
        (
            Clickable {
                interaction: ai, ..
            },
            Clickable {
                interaction: bi, ..
            },
        ) => ai == bi,
        (TapOnTap { .. }, TapOnTap { .. }) => true,
        (TapOnDoubleTap { .. }, TapOnDoubleTap { .. }) => true,
        (TapOnLongPress { .. }, TapOnLongPress { .. }) => true,
        (TapOnPress { .. }, TapOnPress { .. }) => true,
        (DragOnStart { .. }, DragOnStart { .. }) => true,
        (DragOnMove { .. }, DragOnMove { .. }) => true,
        (DragOnEnd { .. }, DragOnEnd { .. }) => true,
        (DragOnCancel { .. }, DragOnCancel { .. }) => true,
        (Focusable { interaction: ai }, Focusable { interaction: bi }) => ai == bi,
        (Hoverable { interaction: ai }, Hoverable { interaction: bi }) => ai == bi,
        (
            PointerHoverIcon {
                icon: ai,
                override_descendants: ao,
            },
            PointerHoverIcon {
                icon: bi,
                override_descendants: bo,
            },
        ) => ai == bi && ao == bo,
        (
            Ripple {
                source: as_,
                color: ac,
                bounded: abc,
                shape: ash,
                state_layer_diameter: asl,
            },
            Ripple {
                source: bs,
                color: bc,
                bounded: bbc,
                shape: bsh,
                state_layer_diameter: bsl,
            },
        ) => {
            as_ == bs
                && ac.same_parameter(bc)
                && abc == bbc
                && crate::graphics::option_same_parameter(ash, bsh)
                && crate::graphics::option_same_parameter(asl, bsl)
        }
        (DrawIcon { spec: a }, DrawIcon { spec: b }) => a == b,
        (
            ImageContent {
                source: a,
                content_scale: as_,
                alignment: aa,
                alpha: aal,
                color_filter: acf,
                filter_quality: afq,
            },
            ImageContent {
                source: b,
                content_scale: bs,
                alignment: ba,
                alpha: bal,
                color_filter: bcf,
                filter_quality: bfq,
            },
        ) => {
            a == b
                && as_ == bs
                && aa == ba
                && aal.same_parameter(bal)
                && crate::graphics::option_same_parameter(acf, bcf)
                && afq == bfq
        }
        (FocusRequesterId { id: ai }, FocusRequesterId { id: bi }) => ai == bi,
        (KbEvent { .. }, KbEvent { .. }) => true,
        (PointerEvent { .. }, PointerEvent { .. }) => true,
        (
            VerticalScroll {
                state: as_,
                reverse: ar,
            },
            VerticalScroll {
                state: bs,
                reverse: br,
            },
        ) => as_.offset.state_id() == bs.offset.state_id() && ar == br,
        (
            LazyScroll {
                content_height: ac,
                reverse: ar,
            },
            LazyScroll {
                content_height: bc,
                reverse: br,
            },
        ) => ac.state_id() == bc.state_id() && ar == br,
        (
            HorizontalScroll {
                state: as_,
                reverse: ar,
            },
            HorizontalScroll {
                state: bs,
                reverse: br,
            },
        ) => as_.offset.state_id() == bs.offset.state_id() && ar == br,
        (NestedScroll { .. }, NestedScroll { .. }) => true,
        // Compared by VALUE, not by Debug: a caller may rebuild the spec (fresh Arc<dyn Interpolator>)
        // every frame, and the comparison runs once per item per frame.
        (AnimateItem(as_), AnimateItem(bs)) => as_.same_parameter(bs),
        (ItemAnimationHost(_), ItemAnimationHost(_)) => true,
        (
            InnerShadow {
                shape: as_,
                color: ac,
                blur: ab,
                offset_x: ax,
                offset_y: ay,
            },
            InnerShadow {
                shape: bs,
                color: bc,
                blur: bb,
                offset_x: bx,
                offset_y: by,
            },
        ) => as_.same_parameter(bs) && ac == bc && ab == bb && ax == bx && ay == by,
        (ClipScrollableContainer { vertical: a }, ClipScrollableContainer { vertical: b }) => {
            a == b
        }
        (Overscroll { effect: a }, Overscroll { effect: b }) => a.same(b),
        // Observation callbacks are rebuilt every composition; identity is the parameter (same rule
        // as Clickable's callback). Without these arms a chain carrying one could never Skip.
        (OnSizeChanged { .. }, OnSizeChanged { .. }) => true,
        (OnGloballyPositioned { .. }, OnGloballyPositioned { .. }) => true,
        (OnPlaced { .. }, OnPlaced { .. }) => true,
        (LayoutId { id: a }, LayoutId { id: b }) => a == b,
        (BringIntoViewRequester { requester: a }, BringIntoViewRequester { requester: b }) => {
            a.same(b)
        }
        // Scene tag: an equal id means the tag did not change. Without this arm the match falls through
        // to `_ => false`, so any modifier chain carrying a `SceneTag` could NEVER Skip — measured
        // consequence: the nav's transition-layer wrapper (which carries one) re-composed and re-measured
        // both scenes' whole content on every visit instead of restoring the cached subtree.
        //
        // A scene host must therefore put everything its wrapper's content closes over into that
        // wrapper's identity (the nav keys each layer by scene key + role + whether a transition is
        // running): a Skip reuses the previous frame's closures, and the tag alone cannot see them.
        (SceneTag { id: a }, SceneTag { id: b }) => a == b,
        // Graphic-layer dynamics are equal: they are evaluated at render time, so an animation does
        // not re-enter the group.
        // Same rule as the background: static parameters compare by value, dynamic ones are the same
        // request, and a static set that changes re-enters.
        (GraphicsLayer { params: ap }, GraphicsLayer { params: bp }) => ap.same_parameter(bp),
        // A slot wrapper's only parameter is which slot it is. Without this arm every text-field slot
        // group re-entered on each pass and re-ran the caller's label/placeholder/icon closures.
        (TextFieldSlot { role: ar }, TextFieldSlot { role: br }) => ar == br,
        // The text field's content summary. Declared through the chain rather than `ctx.changed`
        // because the changed list belongs to the component's own scope group, while the container
        // group compares this chain.
        (TextFieldContentSignature { hash: ah }, TextFieldContentSignature { hash: bh }) => {
            ah == bh
        }
        // The hoisted text-field scroll state: identity, like the scroll containers'.
        (TextFieldScroll { state: as_ }, TextFieldScroll { state: bs }) => {
            as_.offset.state_id() == bs.offset.state_id()
        }
        // The text field's container visuals. Without this arm the match fell through to
        // `_ => false`, so ANY chain carrying a `TextFieldVisual` compared unequal to itself and the
        // field's group could never Skip: every parent recomposition recomposed all its slots, and the
        // `ctx.changed` declarations at the top of `TextField::build` could not take effect.
        //
        // The two `State` handles are remembered at the field's composition position, so identity (the
        // state id) is their parameter: a re-created handle means a different animation to follow.
        (
            TextFieldVisual {
                variant: av,
                shape: ash,
                colors: ac,
                container_color: acc,
                enabled: ae,
                read_only: ar,
                cursor_color: acu,
                indicator_color: ai,
                focus_progress: af,
                offset_mapping: ao,
                supporting: asup,
            },
            TextFieldVisual {
                variant: bv,
                shape: bsh,
                colors: bc,
                container_color: bcc,
                enabled: be,
                read_only: br,
                cursor_color: bcu,
                indicator_color: bi,
                focus_progress: bf,
                offset_mapping: bo,
                supporting: bsup,
            },
        ) => {
            av == bv
                && ash.same_parameter(bsh)
                && ac == bc
                && acc == bcc
                && ae == be
                && ar == br
                && acu == bcu
                && ai.raw.id() == bi.raw.id()
                && af.raw.id() == bf.raw.id()
                && match (ao, bo) {
                    (None, None) => true,
                    (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                    _ => false,
                }
                && asup == bsup
        }
        _ => false,
    }
}

pub(super) fn merge_graphics_params(current: &mut GraphicsLayerParams, next: GraphicsLayerParams) {
    current.scale_x *= next.scale_x;
    current.scale_y *= next.scale_y;
    current.alpha *= next.alpha;
    current.translation_x += next.translation_x;
    current.translation_y += next.translation_y;
    current.rotation_z += next.rotation_z;
    current.rotation_x += next.rotation_x;
    current.rotation_y += next.rotation_y;
    if next.camera_distance != GraphicsLayerParams::default().camera_distance {
        current.camera_distance = next.camera_distance;
    }
    if next.transform_origin != TransformOrigin::CENTER {
        current.transform_origin = next.transform_origin;
    }
    current.clip |= next.clip;
    if next.shadow_elevation > 0.0 {
        current.shadow_elevation = next.shadow_elevation;
    }
    if next.shadow_shape.is_some() {
        current.shadow_shape = next.shadow_shape;
    }
    if next.ambient_shadow_color != DEFAULT_AMBIENT_SHADOW_COLOR {
        current.ambient_shadow_color = next.ambient_shadow_color;
    }
    if next.spot_shadow_color != DEFAULT_SPOT_SHADOW_COLOR {
        current.spot_shadow_color = next.spot_shadow_color;
    }
    if next.color_filter.is_some() {
        current.color_filter = next.color_filter;
    }
}

/// Compare two optional size specs: both absent, or both present and equal by [`size_value_eq`].
fn opt_size_value_eq(a: &Option<SizeValue>, b: &Option<SizeValue>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => size_value_eq(a, b),
        _ => false,
    }
}

/// Two lengths are the same parameter — see [`Dimension::same_parameter`].
fn dimension_eq(a: &Dimension, b: &Dimension) -> bool {
    a.same_parameter(b)
}

fn opt_dimension_eq(a: &Option<Dimension>, b: &Option<Dimension>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => dimension_eq(a, b),
        _ => false,
    }
}

fn size_value_eq(a: &SizeValue, b: &SizeValue) -> bool {
    a.same_parameter(b)
}

/// Open-node Skip fingerprint (type + params).
pub(crate) fn node_key_of(n: &ModifierNode) -> String {
    match n {
        ModifierNode::Draw(d) => format!("draw:{}", d.node_key()),
        ModifierNode::DrawWrap(w) => format!("draw_wrap:{}", w.node_key()),
        ModifierNode::Click(c) => format!("click:{}", c.node_key()),
        ModifierNode::Pointer(p) => format!("pointer:{}", p.node_key()),
        ModifierNode::Key(k) => format!("key:{}", k.node_key()),
        ModifierNode::Layout(l) => format!("layout:{}", l.node_key()),
    }
}
