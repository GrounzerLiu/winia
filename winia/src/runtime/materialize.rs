//! Materializer: composition tree (Slot desc) → layout tree (arena LayoutNode).
//!
//! Split out of composer.rs (SRP) — materialization is the standalone concern of "composition output → layout tree":
//! - `collect_desc_tree` (SlotTable) produces the `DescNode` tree (kept in composer.rs — it must access the slot private fields)
//! - This module consumes DescNode → the arena tree (Skip restore / node reuse / degraded rebuild)
//! - `collect_layout_index` / `collect_node_keys`: collection over the materialized arena (slot_key → node index)

use crate::layout::node::{NodeArena, NodeHandle, NodeIndex};
use crate::runtime::composer::Composer;

#[cfg(test)]
thread_local! {
    pub(crate) static DESC_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static LEAF_UPDATES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static TEXT_WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static CHILD_LINKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Composition-output descriptor tree node (the materialization input).
pub(crate) struct DescNode {
    pub(crate) key: u64,
    /// Skip node (its content was not executed at compose time — desc is empty but not a scope):
    /// at materialization the cached node is restored from prev_node_by_key by key (not rebuilt).
    pub(crate) skip: bool,
    /// Set when this skipped subtree was claimed IN PLACE while the slot tree was walked
    /// (`SlotTable::collect_desc_tree`): the arena already holds this subtree, verified node for node
    /// against the slot tree, and `children` is empty because there was nothing to re-encode. The
    /// materializer then only attaches the node and applies the root's own payload — the per-node
    /// rebuild the descriptor tree exists for happened on an earlier frame and nothing changed since.
    /// `None` means the descriptor (and its children) describe the subtree as usual.
    pub(crate) claimed: Option<usize>,
    pub(crate) modifier: crate::modifier::Modifier,
    /// Within a Skip subtree: whether this frame's build was invoked (the container itself called set_skip_modifier —
    /// modifier is the new value passed in by the parent's re-run and should be applied; descendants did not run — their modifier is default,
    /// so the cached node's modifier is kept to avoid wiping the visuals)
    pub(crate) preserve_modifier: bool,
    pub(crate) policy: Option<Box<dyn crate::layout::MeasurePolicy>>,
    pub(crate) on_remove: Option<Box<dyn FnOnce() + Send>>,
    pub(crate) dirty: bool,
    /// Text-selection registrar (written to the node at materialization — the handoff channel that keeps compose time and materialize time apart)
    pub(crate) registrar: Option<crate::text::selection::SelectionRegistrar>,
    /// Explicitly clear a reused node's old registrar (e.g. when DisableSelection is toggled on).
    pub(crate) clear_registrar: bool,
    /// Focus ring color (written to the node at materialization — captured at compose time, read at render time)
    pub(crate) focus_color: Option<crate::graphics::Color>,
    /// Selection highlight captured at compose time (see `LayoutNode::selection_color`).
    pub(crate) selection_color: Option<crate::graphics::Color>,
    /// IME composing underline color (written to the node at materialization — theme primary captured at compose time; render time
    /// cannot read CompositionLocal, Phase 4.2)
    pub(crate) composing_color: Option<crate::graphics::Color>,
    /// Cursor (TextField) — written to desc at compose time, applied to the node at materialization
    pub(crate) cursor_index: Option<usize>,
    pub(crate) cursor_visible: Option<bool>,
    pub(crate) cursor_visible_visual: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub(crate) cursor_callback: Option<Box<dyn Fn(usize) + Send>>,
    /// Displayed focused flag (text-field-v2 containerization — used to render the cursor/selection; falls back to node.focused)
    pub(crate) display_focused: Option<bool>,
    pub(crate) ime_callback: Option<Box<dyn Fn(&str, Option<(usize, usize)>) + Send>>,
    pub(crate) ime_edit_callback: Option<Box<dyn Fn(crate::layout::node::ImeEdit) + Send>>,
    /// Outer Option: None = not a TextField, unset; Some(r) = the rendered value (r may be None to clear)
    pub(crate) composing_range: Option<Option<std::ops::Range<usize>>>,
    /// Layout direction (captured at compose time — materialization uses it directly, without reading CompositionLocal)
    pub(crate) direction: crate::layout::LayoutDirection,
    /// Some retains the existing links, even when no leaf needs a write.
    pub(crate) leaf_updates: Option<Vec<LeafUpdate>>,
    pub(crate) children: Vec<DescNode>,
}

/// Materialization: composition tree (Slot desc) → layout tree (arena LayoutNode) — the fully separated core.
/// Called at the end of compose (layout only measures).
/// When descs is empty: a second compose in the same frame (prev was drained by the first materialization) keeps the existing tree;
/// when content truly disappears (prev non-empty — a normal compose with no output) the tree is cleared (the old behavior — keeps a stale tree from rendering on).
pub(crate) fn materialize(composer: &mut Composer) -> Option<NodeIndex> {
    // Bump structure_epoch only when descriptors are actually materialized; an in-place
    // whole-tree skip claim leaves child links and keys untouched.
    let mut descs = Vec::new();
    let claims = composer.slot_table.collect_desc_tree(
        &mut descs,
        &composer.arena,
        &mut composer.prev_node_by_key,
        &mut composer.reused_nodes,
    );
    #[cfg(test)]
    {
        composer.skip_claims = claims.0;
        composer.skip_claim_bails = claims.1;
    }
    if claims.2.is_none() {
        composer.arena.mark_structure_changed();
    }
    if descs.is_empty() {
        if !(composer.prev_node_by_key.is_empty() && composer.arena.root.is_some()) {
            composer.arena.root = None;
        }
        return None;
    }
    // Multiple composes in one frame: the first one materialized and drained prev_node_by_key — a second
    // materialize that rebuilds directly would fail every Skip restore (prev empty) → take the defensive degradation (rebuild
    // as Enter) — but **the degraded rebuild of a Skip container loses its child content** (desc=None →
    // empty node → collect caches nothing → buttons etc. vanish permanently). The 8548718 guard (prev empty
    // keeps the old tree) would wrongly block the real Enter content of a second compose (on the AnimatedContent
    // switch frame B's content is dropped → the tree stays on the old content forever).
    // The right fix: rebuild the prev index from the **existing tree** (collect_node_keys) — Skip nodes reuse
    // existing nodes (child content kept) and Enter nodes go through the normal reuse+update path — content is correct and
    // no subtree is lost (the cost of re-hanging the whole tree in one frame only happens on a same-frame second compose — rare).
    //
    // The empty index means two different things, and only one of them wants the repair. It is empty
    // before the first layout of a Composer's life, and on any frame composed without a layout in
    // between (`test_same_frame_second_compose_retains_tree` covers the latter) — there the repair is
    // the only thing that lets the next materialize reuse nodes instead of rebuilding them. It is
    // ALSO empty right after an in-place claim took the whole tree (`try_claim_skipped_subtree`), and
    // there the repair is pure waste: reuse is already guaranteed, and rebuilding the index would add
    // a whole-tree walk to the frame the claim just made cheap. `claims.0` tells the two apart.
    if claims.0 == 0 && composer.prev_node_by_key.is_empty() && composer.arena.root.is_some() {
        crate::runtime::materialize::collect_node_keys(
            &composer.arena,
            composer.arena.root.unwrap(),
            &mut composer.prev_node_by_key,
        );
    }
    composer.arena.root = None;
    // Size the arena before building into it: `alloc` pushes, and a node `Vec` growing 0 → 4000 does it
    // by doubling, moving every node already in it (~500 bytes each) about a dozen times. See
    // `NodeArena::reserve_nodes`.
    composer
        .arena
        .reserve_nodes(composer.slot_table.slot_count_bound());
    for desc in descs {
        materialize_node(composer, desc, None);
    }
    // The prune is NOT called here: at this point the shared-element retention has not run yet,
    // so a node that is about to be detached for a flight (the leaving end of a shared marker)
    // still looks unreachable, and clearing ITS children left the ghost flying empty — measured:
    // the retained card had `children=0` while its rect, alpha and layer order were all correct,
    // which is the reported "the animation starts fully transparent". The compose tail calls
    // `prune_stale_child_links` after `retain_shared_sources`, when "unreachable" really means
    // "not part of this frame's tree or its transition layer".
    claims.2
}

/// A node must be reachable from the root exactly ONCE. Materialize reaches the tree through
/// several paths (fresh Enter, Skip reuse, re-parenting a reused node, the shared element
/// detach), and a listing can survive in a parent that no longer owns the child; with two live
/// paths to one node, the walk in `collect_node_keys` visits it twice and panics with
/// `[dup-key]` — where BOTH printed indices are the same, which is the tell that this is a
/// double listing rather than two nodes sharing a key. (Measured: clicking Back in
/// `shared_transition_image_demo` produced 30 render panics in a row.)
///
/// IMPORTANT: `parent_id` is NOT a tie-breaker, and must not become one — measured, a 0x0 child
/// listed under the live parent carried `parent_id = Some(96)` naming a node that no longer
/// existed, so pruning by that kept the DEAD listing and dropped the live one (the hero vanished
/// from the tree on the return flight). What decides is reachability from `arena.root` or from
/// `transition_layer`: a listing owned by a parent that is not reachable belongs to no tree in
/// this frame and goes away; a listing under a reachable parent survives.
pub(crate) fn prune_stale_child_links(composer: &mut Composer) {
    let nodes = &mut composer.arena.nodes;
    let len = nodes.len();
    // An empty arena has nothing to repair. Anything else is repaired even with no tree at all:
    // with no tree every listing IS stale (nothing is reachable), and an early return on a
    // missing `arena.root` would silently skip exactly the states this function exists to clean.
    if len == 0 {
        return;
    }
    // Which nodes are actually reachable from the root, following the listings as they are
    // now? A listing owned by an UNREACHABLE parent is garbage — that parent is not in the
    // tree this frame — and it is what made a node reachable twice (the panic) or reachable
    // only through a dead parent (the 0x0 hero: it sat in the arena, never measured, and drew
    // nothing). The visited set also makes the walk safe if the lists ever contain a cycle.
    let mut reachable = vec![false; len];
    let mut stack: Vec<usize> = composer.arena.root.into_iter().collect();
    // Detached flight ghosts are rootless BY DESIGN: the transition layer is their home (the
    // source writer's own comment says so). Seeding only `arena.root` marked a ghost unreachable
    // and cleared ITS children — the retained card kept its rect, its opaque alpha and its place
    // in the layer, but drew nothing. That is the reported "the animation starts fully
    // transparent" (measured: the hero region read the theme background on the frame right after
    // the click, while the layer probe showed idx=3 drawn at (16,57) 96x96 with alpha 1.0). The
    // layer's roots are roots.
    stack.extend(composer.transition_layer.iter().copied());
    while let Some(i) = stack.pop() {
        if i >= len || reachable[i] {
            continue;
        }
        reachable[i] = true;
        for &c in nodes[i].children.iter() {
            stack.push(c);
        }
    }
    // Drop duplicate listings inside one parent, and every listing of a child under a parent
    // that is not reachable. A child keeps at least one listing whenever it has one from a
    // reachable parent, which is exactly the case that renders.
    //
    // Duplicates are found with a generation stamp per node instead of a set per parent. The set was
    // two allocations per parent per frame (a `HashSet` and the filtered `Vec`) — at 800 rows, ~1600
    // allocations to check lists that are almost always already correct, and it measured ~180 µs of an
    // idle frame. The stamp buffer is allocated once (indices are dense), and a parent whose list has
    // no duplicate never allocates or rewrites anything at all.
    //
    // The stamp is u64 because it increments once per parent per frame: at 60 fps with 1000 parents
    // that is 60k/s, and a 32-bit counter would wrap in about 20 hours of continuous running.
    let mut dup_stamp: Vec<u64> = vec![0; len];
    let mut stamp: u64 = 0;
    for p in 0..len {
        if nodes[p].children.is_empty() {
            continue;
        }
        if !reachable[p] {
            // Unreachable parents are not part of this frame's tree; their listings only create
            // a second path to live nodes.
            nodes[p].children.clear();
            continue;
        }
        stamp += 1;
        let has_duplicate = nodes[p].children.iter().any(|&c| {
            if c >= len || dup_stamp[c] == stamp {
                true
            } else {
                dup_stamp[c] = stamp;
                false
            }
        });
        if !has_duplicate {
            continue;
        }
        // Rewrite the list in place with a fresh stamp, so the surviving listings keep their order.
        stamp += 1;
        let mut write = 0usize;
        for read in 0..nodes[p].children.len() {
            let c = nodes[p].children[read];
            if c < len && dup_stamp[c] != stamp {
                dup_stamp[c] = stamp;
                nodes[p].children[write] = c;
                write += 1;
            } else {
                crate::debug_log!(
                    "[prune] parent idx={p} drops duplicate child idx={c} (key={:#x}, size={:?})",
                    nodes.get(c).map(|n| n.slot_key).unwrap_or(0),
                    nodes.get(c).map(|n| n.measured_size)
                );
            }
        }
        nodes[p].children.truncate(write);
    }
}

/// Clear leftover TextField-specific fields on a LayoutNode (called on a content-type switch).
/// The **full** cleanup on a content-type switch: when a node switches from a TextField input leaf to a plain
/// Text/Image/RichText, the old cursor/IME/selection/registrar/focus values would pollute
/// the new node's render path. This runs **before** the desc fields are applied (inside the reuse block),
/// and any new values in desc overwrite afterwards, so clearing registrar/focus_color is safe.
fn clear_textfield_state(n: &mut crate::layout::node::LayoutNode) {
    *n.cursor_callback.borrow_mut() = None;
    *n.ime_callback.borrow_mut() = None;
    *n.ime_edit_callback.borrow_mut() = None;
    *n.composing_range.borrow_mut() = None;
    *n.registrar.borrow_mut() = None;
    n.cursor_x.set(0.0);
    n.cursor_height.set(0.0);
    n.cursor_index.set(0);
    n.cursor_visible.set(false);
    // `cursor_visible_visual` is deliberately NOT cleared: the handle outlives a skipped group, and
    // the paint side reads it live (clearing it would drop the caret on the first skip).
    n.display_focused.set(false);
    n.focus_color.set(crate::graphics::Color::TRANSPARENT);
    n.composing_color.set(crate::graphics::Color::TRANSPARENT);
    n.focused = false;
}

/// The **light** cleanup for the Enter fallback (semantic role switch): clears only the TextField-specific IME/cursor/
/// selection fields, **keeping** `registrar`/`focus_color` — this cleanup runs after the desc fields
/// are applied (review 2026-08: wrongly clearing registrar would lose the selection capability of plain Text inside a SelectionContainer;
/// focus_color is likewise maintained by desc).
fn clear_textfield_input_state(n: &mut crate::layout::node::LayoutNode) {
    *n.cursor_callback.borrow_mut() = None;
    *n.ime_callback.borrow_mut() = None;
    *n.ime_edit_callback.borrow_mut() = None;
    *n.composing_range.borrow_mut() = None;
    n.cursor_x.set(0.0);
    n.cursor_height.set(0.0);
    n.cursor_index.set(0);
    n.cursor_visible.set(false);
    // `cursor_visible_visual` is deliberately NOT cleared: the handle outlives a skipped group, and
    // the paint side reads it live (clearing it would drop the caret on the first skip).
    n.display_focused.set(false);
    n.focused = false;
}

/// Only direct, non-interactive labels can bypass the general node lifecycle.
pub(super) fn plain_label(modifier: &crate::modifier::Modifier) -> bool {
    modifier.modifier_nodes().is_empty()
        && matches!(
            modifier.elements(),
            [crate::modifier::ModifierElement::TextContent { on_text_layout: None, .. }]
        )
}

/// The general descriptors stay in `children` in the order of their markers.
pub(crate) enum LeafUpdate {
    General(usize),
    Label {
        idx: usize,
        modifier: Option<crate::modifier::Modifier>,
        dirty: bool,
        color: Option<crate::graphics::Color>,
    },
}

fn patch_leaves(composer: &mut Composer, updates: Vec<LeafUpdate>, children: Vec<DescNode>) {
    let mut general = children.into_iter();
    for update in updates {
        #[cfg(test)]
        LEAF_UPDATES.set(LEAF_UPDATES.get() + 1);
        match update {
            LeafUpdate::General(idx) => {
                let desc = general.next().expect("missing general leaf descriptor");
                apply_node(composer, desc, Attachment::Retain(idx));
            }
            LeafUpdate::Label { idx, modifier, dirty, color } => {
                let mut dirtied = false;
                {
                    let node = &mut composer.arena.nodes[idx];
                    let was_dirty = node.dirty;
                    if let Some(modifier) = modifier {
                        #[cfg(test)]
                        TEXT_WRITES.set(TEXT_WRITES.get() + 1);
                        node.modifier = modifier;
                        node.refresh_text_snapshot();
                        node.dirty = true;
                        dirtied = true;
                    }
                    node.dirty |= dirty;
                    if dirty && !was_dirty {
                        dirtied = true;
                    }
                    if let Some(color) = color {
                        node.selection_color.set(color);
                    }
                }
                if dirtied {
                    composer.arena.mark_dirty_at(idx);
                }
            }
        }
    }
    debug_assert_eq!(general.len(), 0);
}

enum Attachment {
    Root,
    Append(usize),
    Retain(usize),
}

/// Materialize a single desc node (children recursively) — Skip restore / node reuse / degraded rebuild.
pub(crate) fn materialize_node(
    composer: &mut Composer,
    desc: DescNode,
    parent: Option<usize>,
) -> Option<usize> {
    apply_node(composer, desc, parent.map_or(Attachment::Root, Attachment::Append))
}

fn apply_node(composer: &mut Composer, desc: DescNode, attachment: Attachment) -> Option<usize> {
    let DescNode {
        key,
        skip,
        claimed,
        modifier,
        preserve_modifier,
        policy,
        on_remove,
        dirty,
        registrar,
        clear_registrar,
        focus_color,
        selection_color,
        composing_color,
        cursor_index,
        cursor_visible,
        cursor_visible_visual,
        cursor_callback,
        display_focused,
        ime_callback,
        ime_edit_callback,
        composing_range,
        direction,
        leaf_updates,
        children,
    } = desc;
    // Detached across this node's descriptor-driven child rebuild and re-attached at the end: the
    // subcomposed child has no descriptor (see `LayoutNode::subcomposed_child`).
    let mut adopted_child: Option<usize> = None;
    let index = if let Some(idx) = claimed {
        // Claimed in place while the slot tree was walked: the node AND its subtree are already this
        // frame's materialization (verified node for node by `try_claim_skipped_subtree`), so there is
        // nothing to rebuild and — importantly — nothing to clear: the children are the same children.
        // Only the root's own payload is applied, exactly as the skip path below would.
        let n = &mut composer.arena.nodes[idx];
        if !preserve_modifier {
            n.modifier = modifier;
            crate::layout::node::sync_modifier_nodes(n);
            n.layout_direction = direction;
        }
        if !preserve_modifier {
            composer.arena.refresh_modifier_features(idx);
        }
        Some(idx)
    } else if skip {
        // Skip: restore last frame's node (key match — measurements/content kept; children are cleared then
        // re-attached following the slot-tree structure (each child restored from prev_node_by_key —
        // nothing left behind, nothing freed). A missing cache is abnormal — skip defensively.
        // Structure signature (P3-1): this frame's desc direct-child count vs the cached node's direct-child count — after
        // subtree additions/removals (if branches/list items) the slot_key at the same position is still the same; when the signatures differ, abandon the restore
        // (take the None degradation → Enter rebuild), preventing old cached content being misattributed (the root cause of collapse-class bugs).
        // Note: on a signature mismatch **do not remove** — the key is left for the compose tail to recycle (free),
        // otherwise the old node becomes an arena orphan (a leak). So whether the `remove` here sticks is decided by the signature first;
        // on a mismatch the key goes back (rare path, the cost is one insert).
        match composer.take_previous_node(key) {
            Some(idx)
                if children.len()
                    == composer.arena.nodes[idx].children.len()
                        - usize::from(composer.arena.nodes[idx].subcomposed_child.is_some()) =>
            {
                composer.reused_nodes.insert(idx);
                // The subcomposed child is not in the descriptor list, so it is detached across the
                // rebuild and re-attached after it. See `LayoutNode::subcomposed_child`.
                adopted_child = composer.arena.nodes[idx].subcomposed_child.take();
                let n = &mut composer.arena.nodes[idx];
                n.children.clear();
                // Apply this frame's composed modifier (the container itself is Skipped — the modifier
                // passed in from the outer layer may have changed (offset/background and other visual props) — without updating, the visuals stick to old values;
                // descendants (preserve_modifier) keep the cached node's modifier — visuals not cleared)
                if !preserve_modifier {
                    n.modifier = modifier;
                    crate::layout::node::sync_modifier_nodes(n);
                    // Refresh the direction snapshot (the compose-time captured value — a reused node must match the fresh-build path)
                    n.layout_direction = desc.direction;
                }
                #[cfg(debug_assertions)]
                if std::env::var("WINIA_MAT_PROBE").is_ok() {
                    let sz = n.measured_size;
                    eprintln!(
                        "[mat] skip key={:x} preserve={} size=({:.0},{:.0}) text={:?}",
                        key,
                        preserve_modifier,
                        sz.width,
                        sz.height,
                        n.modifier.elements().iter().find_map(|el| match el {
                            crate::modifier::ModifierElement::TextContent { content, .. } =>
                                Some(content.clone()),
                            _ => None,
                        })
                    );
                }
                if !preserve_modifier {
                    composer.arena.refresh_modifier_features(idx);
                }
                // Restore cache — measurement folding (keep the measurements). ⚠ Do not clear dirty unconditionally:
                // on a same-frame second compose (triggered while animation/interaction state is pending), the parent's
                // Skip restore would overwrite the dirty=true the first materialization just set (the text content changed and needs
                // re-measuring) → cached_paragraph keeps the old content → the render draws the old text until an external
                // event triggers recomposition. A normally Skipped node comes from last frame's layout (dirty always false),
                // so keeping the status quo is fine; a same-frame second materialization keeps the dirty set by the first.
                Some(idx)
            }
            removed_idx => {
                // Defensive degradation: the Skip restore failed (no cache / structure signature mismatch) → rebuild as Enter
                // (dirty=true, re-measure). Otherwise the node is missing → subtree collapse (intermittent coordinate corruption).
                // Subtree completeness takes priority over measurement folding — Skip restores once the key is stable next frame.
                // Note: cannot return (it would skip the trailing add_child/children attach) —
                // return Some(idx) to take the unified attach path.
                //
                // Signature mismatch means the key was removed above but must stay for the
                // compose tail to recycle its node; a missing node means there was nothing to
                // remove. Putting a *present* key back is the only case that has to restore it.
                if let Some(idx) = removed_idx {
                    let handle = NodeHandle::capture(&composer.arena.nodes, idx);
                    composer.prev_node_by_key.insert(key, handle);
                }
                let pidx = policy.map(|p| composer.arena.alloc_policy(p));
                let mut node = crate::layout::node::LayoutNode::new(modifier, pidx);
                // Direction uses the compose-time captured value (desc.direction) — CompositionLocal is unreadable at materialize time
                node.layout_direction = desc.direction;
                node.on_remove = on_remove;
                node.slot_key = key;
                // Degraded node: a Skip's desc usually already carries the policy (skip_policy stores the outer-passed value),
                // so this is the final fallback — restore the old measurement folding (avoid measuring a 0 size when policy is still missing).
                //
                // The measurements come from the node this key named — the one just taken out of the
                // reuse index, which no path has written since layout. They must travel with the
                // content box: after `place()` `measured_size` holds the size the PARENT was told, so
                // restoring it without `flight_content_size` resurrects a flight's placeholder as the
                // node's own box (review round 3: this third restore site was missed when the cache
                // gained the field).
                //
                // No node means no measurement to fold, and the rebuild stays dirty — it measures
                // once, which is the conservative direction and what this arm did on a cache miss
                // anyway (measured: the arm itself fires once in the whole library suite).
                if let Some(idx) = removed_idx {
                    let prev = &composer.arena.nodes[idx];
                    node.restore_layout(prev);
                    // Text content difference detection (consistent with the Enter path): when measurements are folded with dirty=false,
                    // a changed TextContent (input/selection) → force a re-measure, so the cached paragraph never holds stale content
                    if let Some(snap) = &prev.last_text
                        && !crate::layout::node::text_content_matches(&node.modifier, snap)
                    {
                        node.mark_dirty();
                    }
                } else {
                    node.mark_dirty();
                }
                node.refresh_text_snapshot();
                let idx = composer.arena.alloc(node);
                #[cfg(debug_assertions)]
                if std::env::var("WINIA_MAT_PROBE").is_ok() {
                    eprintln!(
                        "[mat-fb] key={:x} text={:?}",
                        key,
                        composer.arena.nodes[idx]
                            .modifier
                            .elements()
                            .iter()
                            .find_map(|el| match el {
                                crate::modifier::ModifierElement::TextContent {
                                    content, ..
                                } => Some(content.clone()),
                                _ => None,
                            })
                    );
                }
                Some(idx)
            }
        }
    } else {
        // Reused node: replace the old policy slot (this frame's parameters take effect + the pool does not grow — otherwise every frame's alloc leaks)
        let reused_idx = match attachment {
            Attachment::Retain(idx) => {
                composer.prev_node_by_key.remove(&key);
                Some(idx)
            }
            _ => composer.take_previous_node(key),
        };
        let pidx = if let Some(ridx) = reused_idx {
            if let Some(p) = policy {
                let old = composer.arena.nodes[ridx].measure_policy;
                if let Some(op) = old {
                    composer.arena.policies[op] = p;
                    Some(op)
                } else {
                    Some(composer.arena.alloc_policy(p))
                }
            } else {
                None
            }
        } else {
            policy.map(|p| composer.arena.alloc_policy(p))
        };
        let idx = if let Some(idx) = reused_idx {
            composer.reused_nodes.insert(idx);
            // Detach the subcomposed child before the descriptor-driven rebuild, re-attach after
            // (see `LayoutNode::subcomposed_child`). Its index stays valid: no arena slot is reused
            // between here and the re-attach.
            adopted_child = composer.arena.nodes[idx].subcomposed_child.take();
            let n = &mut composer.arena.nodes[idx];
            let children_changed = leaf_updates.is_none()
                && n.children.len() != children.len() + usize::from(adopted_child.is_some());
            if leaf_updates.is_none() {
                n.children.clear();
            }
            // Re-judge the content type from the new modifier (the reuse path does not rebuild the node — the
            // content-kind flags must be kept in sync, otherwise measure_node takes the wrong path from the stale flags:
            // text→plain leaf (width collapse) or plain→text (wrongly taking the text layout path))
            let old_has_text = n.has_text_content;
            let old_has_richtext = n.has_richtext_content;
            let old_has_image = n.has_image_content;
            n.has_text_content = crate::layout::node::modifier_has_text(&modifier);
            n.has_richtext_content = crate::layout::node::modifier_has_richtext(&modifier);
            n.has_image_content = crate::layout::node::modifier_has_image(&modifier);
            // Clear the cached paragraph only when the content type changed (static text reused across frames keeps its cache —
            // clearing it every frame would rebuild the Skia Paragraph on every render, hurting performance)
            if n.has_text_content != old_has_text
                || n.has_richtext_content != old_has_richtext
                || n.has_image_content != old_has_image
            {
                *n.cached_paragraph.borrow_mut() = None;
                // The text snapshot travels with the paragraph it was compared against: the compare
                // below is skipped for a node with no text, so a stale snapshot would survive a
                // text→box→text round trip and let a node whose paragraph was cleared fold over it.
                n.last_text = None;
                // Reset the TextField-specific fields on a content-type switch (stale old semantics do not apply to the new type;
                // if the new type needs these fields, desc conditionally writes back the correct values)
                clear_textfield_state(n);
            }
            #[cfg(test)]
            if n.has_text_content {
                TEXT_WRITES.set(TEXT_WRITES.get() + 1);
            }
            n.modifier = modifier;
            crate::layout::node::sync_modifier_nodes(n);
            // Refresh the direction snapshot (a reused node must match the fresh-build path — the compose-time captured value)
            n.layout_direction = desc.direction;
            n.measure_policy = pidx; // explicit assignment (None clears it — prevents a stale policy surviving a type switch)
            n.on_remove = on_remove;
            n.slot_key = key;
            // Removing the last child has no dirty descendant to bubble. A changed child count must
            // invalidate the parent directly, or its cached placement can overwrite a removed node.
            // NEVER clear a dirty flag that an earlier materialization in the SAME frame set: a
            // second compose pass (state written during the frame, multi-pass convergence) rebuilds
            // the descriptor with `dirty=false`, and overwriting here dropped the re-measure the first
            // pass had asked for. Measured on the text demo through the debug server: picking `weight
            // Bold` gave `desc_dirty=true now_dirty=true weight=700` and then, in the same frame,
            // `desc_dirty=false now_dirty=false weight=700` — the sample painted its old paragraph
            // (intrinsic 595.3) forever, while the slot and summary had already moved to Bold.
            let was_dirty = n.dirty;
            n.dirty = n.dirty || dirty || children_changed;
            let became_dirty = n.dirty && !was_dirty;
            // A subcomposing node is re-measured when the COMPOSITION changed, not every frame: the
            // descriptor's `dirty` (a slot that re-ran, or a node that was rebuilt) is what says its
            // content may differ, and the assignment above already carries it. The unconditional
            // version of this rule is what re-composed every subcomposition on every frame — measured on
            // the bench's `subcompose` scene as 63233 µs for an idle 800-row frame against 621 µs for the
            // same tree with plain containers, ≈78 µs per node (docs/benchmarks.md, "What a
            // measure-time subcomposition costs a frame").
            // Reset scroll metadata: judge per axis (the vertical/horizontal axis viewports are independent) —
            // on a vertical↔horizontal single-axis switch the removed axis's values must also be zeroed
            // (scenario: a node switches from vertical scroll to horizontal scroll, the old vertical viewport lingers)
            let has_vscroll = n.modifier.vertical_scroll_state().is_some();
            let has_hscroll = n.modifier.horizontal_scroll_state().is_some();
            if !has_vscroll {
                n.scroll_viewport_height = 0.0;
                n.scroll_content_height = 0.0;
            }
            if !has_hscroll {
                n.scroll_viewport_width = 0.0;
                n.scroll_content_width = 0.0;
            }
            if !has_vscroll && !has_hscroll {
                n.scroll_reverse = false;
            }
            if !matches!(attachment, Attachment::Retain(_)) {
                n.parent_id = None;
            }
            // Text content change detection: the dependency is registered on the parent container → the leaf Slot is Clean but TextContent changed
            // (input/selection) — without a re-measure cached_paragraph holds old content (the input never shows).
            // The comparison reads the snapshot of the node's LAST materialization, which is exactly
            // what the node now carries: this needs no map lookup (that lookup was one hash per reused
            // node per frame), and it is gated on the text flags so a node with no text — the vast
            // majority in a box tree — never walks its modifier here at all.
            let text_changed = !dirty && !n.text_snapshot_matches();
            if became_dirty {
                composer.arena.dirty_nodes.push(idx);
            }
            if text_changed {
                composer.arena.mark_dirty_at(idx);
            }
            composer.arena.refresh_modifier_features(idx);
            if composer.arena.nodes[idx].registrar.borrow().is_none() && !composer.arena.registrar_nodes.is_empty() {
                composer.arena.registrar_nodes.remove(&idx);
            }
            idx
        } else {
            // A node that is neither reused nor restored: the previous frame's node for this key would
            // have been in the reuse index, and it is not (the branch above would have taken it). There
            // is therefore nothing to fold, and the node starts dirty — it measures once and settles.
            let mut node = crate::layout::node::LayoutNode::new(modifier, pidx);
            // Direction uses the compose-time captured value (desc.direction) — CompositionLocal is unreadable at materialize time
            node.layout_direction = desc.direction;
            node.on_remove = on_remove;
            node.slot_key = key;
            composer.arena.alloc(node)
        };
        Some(idx)
    };
    let Some(index) = index else {
        // A failed Skip restore was already degraded to Enter (node rebuilt) above — Enter is always Some here,
        // and that is just the fallback (children were already handled recursively by the degrade/Enter paths)
        return None;
    };
    // Keep the produced node's `last_text` in step with the modifier it now carries — including the
    // claimed and skip paths above, which may have replaced it. ONE place, after every arm, because
    // the reuse arm's compare reads the value this replaces and the arms that do not compare at all
    // would otherwise leave a snapshot from before their modifier was applied (the next frame's
    // compare would then see a difference and re-measure a node nothing changed). It allocates only
    // when the text actually moved.
    composer.arena.nodes[index].refresh_text_snapshot();
    // Apply the text selection registrar (written to desc at compose time — lands on the node at materialization;
    // nodes on the Skip restore path keep their cached registrar and do not go through here)
    if let Some(reg) = registrar {
        composer.arena.set_node_registrar(index, Some(reg));
    } else if clear_registrar {
        composer.arena.set_node_registrar(index, None);
    }
    // Apply the focus ring color (captured at compose time — written by the Enter path; Skip restore keeps the cached value)
    if let Some(color) = focus_color {
        composer.arena.nodes[index].focus_color.set(color);
    }
    if let Some(color) = selection_color {
        composer.arena.nodes[index].selection_color.set(color);
    }
    // Apply the IME composing underline color (captured at compose time — written by the Enter path; Skip restore keeps the cached value)
    if let Some(color) = composing_color {
        composer.arena.nodes[index].composing_color.set(color);
    }
    // Apply cursor/IME/selection (written to desc at compose time — Enter path; Skip restore keeps the cached values)
    // First record whether desc provides these fields (the conditionals move the values, so cache the flags early)
    let desc_has_ime = ime_callback.is_some() || ime_edit_callback.is_some();
    let desc_has_cursor = cursor_callback.is_some();
    if let Some(ci) = cursor_index {
        composer.arena.nodes[index].cursor_index.set(ci);
    }
    if let Some(cv) = cursor_visible {
        composer.arena.nodes[index].cursor_visible.set(cv);
    }
    // The draw-layer handle: a blink flip writes it and repaints, no recomposition involved.
    if let Some(v) = cursor_visible_visual {
        composer.arena.nodes[index].cursor_visible_visual = Some(v);
    }
    if let Some(cb) = cursor_callback {
        *composer.arena.nodes[index].cursor_callback.borrow_mut() = Some(cb);
    }
    if let Some(df) = display_focused {
        composer.arena.nodes[index].display_focused.set(df);
    }
    if let Some(icb) = ime_callback {
        *composer.arena.nodes[index].ime_callback.borrow_mut() = Some(icb);
    }
    if let Some(icb) = ime_edit_callback {
        *composer.arena.nodes[index].ime_edit_callback.borrow_mut() = Some(icb);
    }
    // Composing range: apply whenever Some(r) (r=None clears; None = not a TextField, untouched)
    if let Some(r) = composing_range {
        *composer.arena.nodes[index].composing_range.borrow_mut() = r;
    }
    // On the Enter path, when desc provides no IME/cursor callbacks but the old node has leftover TextField state,
    // clear it (semantic role switch: TextField input leaf → plain Text). The Skip path keeps the old values.
    // ⚠ Use the light variant (do not clear registrar/focus_color) — this runs after the desc fields are applied;
    // wrongly clearing registrar would lose the selection capability of plain Text inside a SelectionContainer (review 2026-08).
    if !skip && !desc_has_ime && !desc_has_cursor {
        let n = &mut composer.arena.nodes[index];
        if n.ime_callback.borrow().is_some()
            || n.ime_edit_callback.borrow().is_some()
            || n.cursor_callback.borrow().is_some()
        {
            clear_textfield_input_state(n);
        }
    }
    match attachment {
        Attachment::Root => composer.arena.root = Some(index),
        Attachment::Append(parent) => {
            #[cfg(test)]
            CHILD_LINKS.set(CHILD_LINKS.get() + 1);
            composer.arena.add_child(parent, index);
        }
        Attachment::Retain(expected) => debug_assert_eq!(index, expected),
    }
    if let Some(updates) = leaf_updates {
        patch_leaves(composer, updates, children);
    } else {
        for child in children {
            apply_node(composer, child, Attachment::Append(index));
        }
    }
    // Re-attach the subcomposed child last, and keep the field in step so the next frame's rebuild
    // can detach it again — and so the Skip arm's shape check can subtract it.
    if let Some(child) = adopted_child {
        composer.arena.add_child(index, child);
        composer.arena.nodes[index].subcomposed_child = Some(child);
        composer.reused_nodes.insert(child);
        // Replay the subtree's measurements: they were taken when the subcomposition laid itself out,
        // and this node has no policy to measure the adopted child with (see
        // `LayoutNode::subcomposed_measurements`).
        let cached = std::mem::take(&mut composer.arena.nodes[index].subcomposed_measurements);
        for (offset, size) in &cached {
            let target = child + offset;
            if target < composer.arena.nodes.len() {
                composer.arena.nodes[target].measured_size = *size;
                composer.reused_nodes.insert(target);
            }
        }
        composer.arena.nodes[index].subcomposed_measurements = cached;
    }
    // New or changed descendants must be measured before a clean ancestor can fold. Waiting for
    // collect_layout_index (which runs after measurement) leaves newly inserted children at 0x0.
    if composer.arena.nodes[index]
        .children
        .iter()
        .any(|&child| composer.arena.nodes[child].dirty)
    {
        composer.arena.mark_dirty_at(index);
    }
    Some(index)
}

/// Rebuilds the reuse index (`slot_key` → arena index, what `start_node` and the claim walk use to
/// find last frame's node) in one post-order walk, bubbling `dirty` from child to parent on the way.
///
/// This walk used to fill a SECOND map in the same visit — a per-node cache (`slot_key` →
/// `CachedNode`) that materialize read back — and that half was the expensive one: measured by
/// ablation at **~200 µs of an idle 800-row layout** against **~52 µs** for this index, because the
/// cost is the value's memory traffic (a whole node snapshot against a `usize`) and not the hashing
/// (`docs/benchmarks.md`). The cache is gone (see `LayoutNode::last_text` and the readers in
/// `materialize`): its content lived in the nodes the arena already keeps.
///
/// Post-order is required: `dirty` bubbles from child to parent here, so a parent with a dirty
/// descendant is marked dirty and cannot fold its measurement. The duplicate-key check is
/// order-independent (it fires on whichever node is inserted second).
///
/// The map is RESERVED up front. `LayoutTransaction` moves the previous frame's map out for rollback,
/// so it starts empty with no capacity — and growing a `HashMap` into 4000 entries rehashes it
/// several times, measured at 128 µs of an idle 800-row layout, more than the clone the move removed.
/// `arena.nodes.len()` is an upper bound (slots not reachable from the root are never inserted), and a
/// map that already has capacity pays a comparison here instead of an allocation.
///
/// Children are read by INDEX rather than cloned. The original cloned each node's `children` (a `Vec`)
/// to satisfy the borrow checker while recursing — one heap allocation per node, per frame, for zero
/// information: the recursive call takes `&mut NodeArena`, but copying one `usize` out of it ends the
/// borrow just as well.
pub(crate) fn collect_layout_index(
    arena: &mut NodeArena,
    idx: usize,
    keys: &mut NodeIndex,
) {
    keys.reserve(arena.nodes.len());
    collect_layout_index_rec(arena, idx, None, 0, keys);
}

fn collect_layout_index_rec(
    arena: &mut NodeArena,
    idx: usize,
    parent: Option<usize>,
    depth: usize,
    keys: &mut NodeIndex,
) {
    // Recurse into children first (post-order), so dirty bubbles from child to parent
    let child_count = arena.nodes[idx].children.len();
    for i in 0..child_count {
        let c = arena.nodes[idx].children[i];
        collect_layout_index_rec(arena, c, Some(idx), depth + 1, keys);
        if arena.nodes[c].dirty {
            arena.mark_dirty_at(idx);
        }
    }
    insert_reuse_key(arena, idx, parent, depth, keys);
}


/// Push a dirty child up to its parent without touching the reuse index.
///
/// The index walk does both jobs, and they depend on different facts: the map depends on the tree
/// SHAPE, the bubbling depends on which nodes are dirty. On a frame that changed a label, the shape
/// is untouched while one node became dirty, so rebuilding the map (49 µs of the walk's 77 µs at
/// 4001 slots) buys nothing and this pass does only the bubble.
pub(crate) fn collect_layout_bubble(nodes: &mut [crate::layout::node::LayoutNode], idx: usize) {
    fn rec(nodes: &mut [crate::layout::node::LayoutNode], idx: usize) {
        let child_count = nodes[idx].children.len();
        for i in 0..child_count {
            let c = nodes[idx].children[i];
            rec(nodes, c);
            if nodes[c].dirty {
                nodes[idx].dirty = true;
            }
        }
    }
    rec(nodes, idx);
}

/// Benchmark-only view of the index walk, so one release process can price its three parts
/// (child traversal, key insertion, dirty bubbling) against the same arena.
#[cfg(feature = "bench-internals")]
#[doc(hidden)]
pub struct BenchIndexWalk {
    keys: NodeIndex,
}

#[cfg(feature = "bench-internals")]
impl BenchIndexWalk {
    pub fn new(capacity: usize) -> Self {
        let mut keys = NodeIndex::default();
        keys.reserve(capacity);
        Self { keys }
    }

    pub fn clear(&mut self) {
        self.keys.clear();
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Walk the tree the way `collect_layout_index` does, with either part switched off, and
    /// return the number of nodes visited.
    pub fn run(
        &mut self,
        nodes: &[crate::layout::node::LayoutNode],
        root_idx: usize,
        insert: bool,
        bubble: bool,
    ) -> usize {
        fn rec(
            nodes: &[crate::layout::node::LayoutNode],
            idx: usize,
            insert: bool,
            bubble: bool,
            keys: &mut NodeIndex,
        ) -> (bool, usize) {
            let mut child_dirty = false;
            let mut visited = 1;
            for i in 0..nodes[idx].children.len() {
                let c = nodes[idx].children[i];
                let (dirty, count) = rec(nodes, c, insert, bubble, keys);
                child_dirty |= dirty;
                visited += count;
            }
            if insert {
                keys.insert(nodes[idx].slot_key, NodeHandle::capture(nodes, idx));
            }
            let dirty = if bubble {
                child_dirty || nodes[idx].dirty
            } else {
                child_dirty
            };
            (dirty, visited)
        }
        let (_, visited) = rec(nodes, root_idx, insert, bubble, &mut self.keys);
        visited
    }
}

/// Collect the slot_key → index map for every node in the arena tree (used by Phase D node reuse).
/// Two nodes with the same slot_key = key collision (fail-fast panic — never silently overwrite:
/// an overwrite means the previous node's state is lost + node identity is misplaced — dup-key is the
/// last line of defense against composition bugs; the debug info includes key/node index/overwritten position).
///
/// Standalone because `materialize`'s repair path (`compose` without a `layout` in between) rebuilds
/// ONLY the index from the tree it already has; the cache it does not touch.
pub(crate) fn collect_node_keys(
    arena: &NodeArena,
    idx: usize,
    map: &mut NodeIndex,
) {
    map.reserve(arena.nodes.len());
    collect_node_keys_with_parent(arena, idx, None, map, 0);
}

#[cfg(test)]
thread_local! {
    pub(crate) static REFILL_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn collect_node_keys_with_parent(
    arena: &NodeArena,
    idx: usize,
    parent: Option<usize>,
    map: &mut NodeIndex,
    depth: usize,
) {
    #[cfg(test)]
    REFILL_VISITS.set(REFILL_VISITS.get() + 1);
    insert_reuse_key(arena, idx, parent, depth, map);
    // Same index-not-clone rule as the fused walk (110 µs of an idle 800-row layout).
    let child_count = arena.nodes[idx].children.len();
    for i in 0..child_count {
        let c = arena.nodes[idx].children[i];
        collect_node_keys_with_parent(arena, c, Some(idx), map, depth + 1);
    }
}

/// Inserts `slot_key → idx`, panicking on a collision. Shared by the fused walk and the index-only
/// one so the diagnostic — which is the whole point of this being a fail-fast — cannot drift.
fn insert_reuse_key(
    arena: &NodeArena,
    idx: usize,
    parent: Option<usize>,
    depth: usize,
    map: &mut NodeIndex,
) {
    let handle = NodeHandle::capture(&arena.nodes, idx);
    if let Some(previous) = map.insert(arena.nodes[idx].slot_key, handle) {
        let prev = previous.index;
        let (a, b) = (&arena.nodes[idx], &arena.nodes[prev]);
        let parent_desc = parent
            .map(|p| format!("parent idx={} sk={:#x}", p, arena.nodes[p].slot_key))
            .unwrap_or_else(|| "root".to_string());
        panic!(
            "[dup-key] slot_key collision: sk={:#x} node idx={} pos={:?} size={:?} \
             {} (depth={}) overwrites idx={} pos={:?} size={:?}. Check structural keys \
             and list instance isolation.",
            a.slot_key, idx, a.position, a.measured_size, parent_desc, depth, prev,
            b.position, b.measured_size
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The CALL SITE, not the rule: the repair has to happen on every compose. When it lived
    /// inside `retain_shared_sources` — a hook that returns early for a composer with no shared
    /// content — a stale listing survived and walked into the `[dup-key]` guard during layout
    /// (measured in review: `mid.children after retain = [2, 2]` for a composer with no shared
    /// content, versus `[2]` with one shared endpoint present). This fails if the prune stops
    /// running on the default path, which no other test covers.
    #[test]
    fn a_composer_without_shared_content_still_prunes() {
        use crate::layout::node::LayoutNode;
        let mut composer = Composer::new();
        let leaf = composer.arena.alloc(LayoutNode::default());
        let orphan = composer.arena.alloc(LayoutNode::default());
        // Not reachable from any tree, and listing the same child twice: the stale shape.
        composer.arena.nodes[orphan].children.push(leaf);
        composer.arena.nodes[orphan].children.push(leaf);

        composer.compose(|_ctx| {});

        assert!(
            composer.arena.nodes[orphan].children.is_empty(),
            "every compose must clear the listings of an unreachable parent, shared content or not"
        );
    }

    /// The listing rule the image demo's Back crash rests on, pinned at the rule level: a node
    /// ends up with ONE listing, and listings owned by a parent that is not reachable from the
    /// root go away — those parents are not part of this frame, and a second path to a live node
    /// is what makes the walk in `collect_node_keys` visit it twice (`[dup-key]`, both printed
    /// indices equal) or leaves it reachable only through a dead parent (present but never
    /// measured, 0x0, drawing nothing).
    ///
    /// The arena is constructed here because the precondition cannot be produced through
    /// composition instead: measured, six attempts at that all came back clean, since the
    /// compose that follows rebuilds a parent's `children` before the key walk runs. This is
    /// therefore a rule-level lock, NOT a reproduction of the demo's runtime path — the runtime
    /// evidence is the debug-server run (`[dup-key]` 90 -> 0 over three round trips).
    #[test]
    fn prune_keeps_one_listing_and_drops_unreachable_parents() {
        use crate::layout::node::LayoutNode;
        let mut composer = Composer::new();
        let root = composer.arena.alloc(LayoutNode::default());
        let mid = composer.arena.alloc(LayoutNode::default());
        let leaf = composer.arena.alloc(LayoutNode::default());
        let orphan = composer.arena.alloc(LayoutNode::default());
        composer.arena.root = Some(root);
        composer.arena.add_child(root, mid);
        composer.arena.add_child(mid, leaf);
        // A stale listing under a parent that is NOT reachable from the root, plus a duplicate
        // listing under the reachable one: both shapes seen in the demo.
        composer.arena.nodes[orphan].children.push(leaf);
        composer.arena.nodes[mid].children.push(leaf);

        prune_stale_child_links(&mut composer);

        assert_eq!(
            composer.arena.nodes[mid]
                .children
                .iter()
                .filter(|&&c| c == leaf)
                .count(),
            1,
            "the reachable parent keeps exactly one listing"
        );
        assert!(
            composer.arena.nodes[mid].children.contains(&leaf),
            "…and it is the listing that survives"
        );
        assert!(
            composer.arena.nodes[orphan].children.is_empty(),
            "an unreachable parent keeps no listings"
        );
    }

    /// The duplicate repair rewrites the list IN PLACE (a stamp per node, no per-parent set), so its
    /// two properties are worth pinning: the surviving listings keep their relative order, and an
    /// out-of-range index is dropped like a duplicate rather than kept.
    #[test]
    fn prune_rewrites_a_duplicate_list_in_place_keeping_order() {
        use crate::layout::node::LayoutNode;
        let mut composer = Composer::new();
        let root = composer.arena.alloc(LayoutNode::default());
        let a = composer.arena.alloc(LayoutNode::default());
        let b = composer.arena.alloc(LayoutNode::default());
        let c = composer.arena.alloc(LayoutNode::default());
        composer.arena.root = Some(root);
        composer.arena.add_child(root, a);
        composer.arena.add_child(root, b);
        composer.arena.add_child(root, c);
        // [a, b, a, c, OUT-OF-RANGE] — the duplicate is not adjacent, and the last entry names no node.
        let out_of_range = composer.arena.nodes.len() + 7;
        composer.arena.nodes[root].children = vec![a, b, a, c, out_of_range];

        prune_stale_child_links(&mut composer);

        assert_eq!(
            composer.arena.nodes[root].children,
            vec![a, b, c],
            "duplicates and out-of-range listings are dropped, the rest keep their order"
        );
    }
}
