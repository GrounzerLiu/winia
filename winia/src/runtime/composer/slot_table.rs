use super::*;

// ── SlotTable ──

/// A node description (a composition product — held by the composition tree, materialized into a LayoutNode during the layout phase)
pub(super) struct NodeDesc {
    pub(super) key: u64,
    pub(super) modifier: Modifier,
    pub(super) policy: Option<Box<dyn MeasurePolicy>>,
    pub(super) on_remove: Option<Box<dyn FnOnce() + Send>>,
    /// Whether this frame needs re-measuring (the Dirty state from start_slot — slot.dirty is consumed and cleared to false in
    /// start_slot, so it must be carried from the desc at materialization time)
    pub(super) dirty: bool,
    /// Text-selection registrar (written by set_current_node_registrar during composition — applied at materialization)
    pub(super) registrar: Option<crate::text::selection::SelectionRegistrar>,
    pub(super) clear_registrar: bool,
    /// Focus-ring color (written by set_current_node_focus_color during composition — applied at materialization;
    /// the CompositionLocal has exited by render time, so it must be captured during composition)
    pub(super) focus_color: Option<crate::graphics::Color>,
    /// Selection highlight color (written by set_current_node_selection_color during composition — same channel as focus_color)
    pub(super) selection_color: Option<crate::graphics::Color>,
    /// IME composing-underline color (written by set_current_node_composing_color during composition —
    /// applied at materialization; render time cannot read CompositionLocal (Phase 4.2), so the theme primary is captured during composition)
    pub(super) composing_color: Option<crate::graphics::Color>,
    /// Cursor (TextField) — written during composition, applied at materialization (node_stack is retired —
    /// there is no arena node during composition, so writing the node directly would silently do nothing)
    pub(super) cursor_index: Option<usize>,
    pub(super) cursor_visible: Option<bool>,
    /// Draw-layer cursor visibility: a blink that writes this handle repaints without recomposing
    /// (the caret is a paint-time property; the bool above is the one-shot snapshot).
    pub(super) cursor_visible_visual: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub(super) cursor_callback: Option<Box<dyn Fn(usize) + Send>>,
    /// Display-focused flag (text-field-v2 containerization: focus/interaction live on the container node, and the input
    /// child node needs this composition-time flag to render the cursor/selection — the render side prefers it and falls back to node.focused)
    pub(super) display_focused: Option<bool>,
    /// IME preedit callback (TextField — called directly by app.rs's Ime::Preedit)
    pub(super) ime_callback: Option<Box<dyn Fn(&str, Option<(usize, usize)>) + Send>>,
    /// IME commit/delete callback (TextField — called by app.rs's Ime::Commit / DeleteSurrounding)
    pub(super) ime_edit_callback: Option<Box<dyn Fn(crate::layout::node::ImeEdit) + Send>>,
    /// IME composing range (used to draw the underline at render time) — the outer Option distinguishes "unset" from "cleared"
    pub(super) composing_range: Option<Option<std::ops::Range<usize>>>,
    /// Layout direction (captured during composition — CompositionLocal is read inside the provides scope;
    /// materialization runs after the composition callback — by then the theme's provider has left the scope,
    /// so it must be carried from the desc; otherwise in RTL a node snapshot is always Ltr → offset/padding mirroring breaks)
    pub(super) direction: crate::layout::LayoutDirection,
}

impl NodeDesc {
    fn into_tree_node(self) -> crate::runtime::materialize::DescNode {
        #[cfg(test)]
        crate::runtime::materialize::DESC_BUILDS.with(|n| n.set(n.get() + 1));
        crate::runtime::materialize::DescNode {
            key: self.key,
            skip: false,
            modifier: self.modifier,
            preserve_modifier: false,
            policy: self.policy,
            on_remove: self.on_remove,
            dirty: self.dirty, // the Dirty state from start_slot (slot.dirty already consumed)
            registrar: self.registrar,
            clear_registrar: self.clear_registrar,
            focus_color: self.focus_color,
            selection_color: self.selection_color,
            composing_color: self.composing_color,
            cursor_index: self.cursor_index,
            cursor_visible: self.cursor_visible,
            cursor_visible_visual: self.cursor_visible_visual,
            cursor_callback: self.cursor_callback,
            display_focused: self.display_focused,
            ime_callback: self.ime_callback,
            ime_edit_callback: self.ime_edit_callback,
            composing_range: self.composing_range,
            direction: self.direction,
            claimed: None,
            leaf_updates: None,
            children: Vec::new(),
        }
    }
}

/// Maximum entries kept inline in a flat `Vec` before promoting to a boxed `HashMap`.
const REMEMBERED_SMALL_CAP: usize = 8;

/// Compact per-slot remembered value storage: zero heap allocation when empty, a linear `Vec`
/// for up to 8 entries (avoiding per-slot `HashMap` bucket allocation and hashing), and a boxed
/// `HashMap` only for dense slots.
#[derive(Default)]
pub(super) enum RememberedStore {
    #[default]
    Empty,
    Small(Vec<(u64, u64, Box<dyn Any>)>),
    Map(Box<HashMap<u64, (u64, Box<dyn Any>)>>),
}

impl RememberedStore {
    pub(super) fn get_mut(&mut self, key: u64) -> Option<(&mut u64, &mut Box<dyn Any>)> {
        match self {
            Self::Empty => None,
            Self::Small(entries) => entries
                .iter_mut()
                .find(|(k, _, _)| *k == key)
                .map(|(_, pass, val)| (pass, val)),
            Self::Map(map) => map.get_mut(&key).map(|(pass, val)| (pass, val)),
        }
    }

    pub(super) fn insert(&mut self, key: u64, value: (u64, Box<dyn Any>)) -> Option<(u64, Box<dyn Any>)> {
        match self {
            Self::Empty => {
                *self = Self::Small(vec![(key, value.0, value.1)]);
                None
            }
            Self::Small(entries) => {
                if let Some((_, used_pass, existing)) = entries.iter_mut().find(|(k, _, _)| *k == key) {
                    let prev = (
                        std::mem::replace(used_pass, value.0),
                        std::mem::replace(existing, value.1),
                    );
                    return Some(prev);
                }
                if entries.len() < REMEMBERED_SMALL_CAP {
                    entries.push((key, value.0, value.1));
                    return None;
                }
                let mut map = HashMap::with_capacity(entries.len() + 1);
                for (k, p, v) in entries.drain(..) {
                    map.insert(k, (p, v));
                }
                map.insert(key, value);
                *self = Self::Map(Box::new(map));
                None
            }
            Self::Map(map) => map.insert(key, value),
        }
    }

    pub(super) fn remove(&mut self, key: u64) -> Option<(u64, Box<dyn Any>)> {
        match self {
            Self::Empty => None,
            Self::Small(entries) => {
                let idx = entries.iter().position(|(k, _, _)| *k == key)?;
                let (_, pass, val) = entries.swap_remove(idx);
                if entries.is_empty() {
                    *self = Self::Empty;
                }
                Some((pass, val))
            }
            Self::Map(map) => {
                let removed = map.remove(&key);
                if map.is_empty() {
                    *self = Self::Empty;
                }
                removed
            }
        }
    }

    pub(super) fn has_unused(&self, pass: u64) -> bool {
        match self {
            Self::Empty => false,
            Self::Small(entries) => entries.iter().any(|(_, used_pass, _)| *used_pass != pass),
            Self::Map(map) => map.values().any(|(used_pass, _)| *used_pass != pass),
        }
    }

    pub(super) fn take_unused(&mut self, pass: u64) -> Vec<(u64, (u64, Box<dyn Any>))> {
        let mut removed = Vec::new();
        match self {
            Self::Empty => {}
            Self::Small(entries) => {
                let mut i = 0;
                while i < entries.len() {
                    if entries[i].1 != pass {
                        let (k, p, v) = entries.swap_remove(i);
                        removed.push((k, (p, v)));
                    } else {
                        i += 1;
                    }
                }
                if entries.is_empty() {
                    *self = Self::Empty;
                }
            }
            Self::Map(map) => {
                let dead_keys: Vec<u64> = map
                    .iter()
                    .filter_map(|(&k, (used_pass, _))| (*used_pass != pass).then_some(k))
                    .collect();
                for k in dead_keys {
                    if let Some(v) = map.remove(&k) {
                        removed.push((k, v));
                    }
                }
                if map.is_empty() {
                    *self = Self::Empty;
                }
            }
        }
        removed
    }

    pub(super) fn retain_pass(&mut self, pass: u64) {
        match self {
            Self::Empty => {}
            Self::Small(entries) => {
                entries.retain(|(_, used_pass, _)| *used_pass == pass);
                if entries.is_empty() {
                    *self = Self::Empty;
                }
            }
            Self::Map(map) => {
                map.retain(|_, (used_pass, _)| *used_pass == pass);
                if map.is_empty() {
                    *self = Self::Empty;
                }
            }
        }
    }
}

/// One slot of a composed node. Each composable call corresponds to one Slot.
pub(super) struct Slot {
    pub(super) key: u64,
    /// Remembered values keyed by call-site key alongside the compose pass that last used them.
    pub(super) remembered: RememberedStore,
    pub(super) children: Vec<Slot>,
    /// Whether execution is needed on recomposition (flagged by State changes)
    pub(super) dirty: bool,
    /// Total slot count of this slot's subtree in the current frame (including itself; used to replay on skip)
    pub(super) children_count: usize,
    /// Whether this is a composition scope (a scope node without a LayoutNode — dependency registration target + invalidation propagation unit)
    pub(super) is_scope: bool,
    /// Previous frame's parameters (written by `ComposeCtx::changed`, compared in order — mirrors Compose's `$composer.changed`)
    pub(super) params: Vec<Box<dyn ParamValue>>,
    /// Node description (composition product) — None for an is_scope or pure-composition Slot (consumed at the materialization phase)
    pub(super) desc: Option<NodeDesc>,
    /// Whether visited this frame (set true by start_slot; cleared by reset every frame) — materialization collects only active
    /// slots: on a structural fallback (content builds fewer children) leftover slots from the previous frame at the tail are not collected —
    /// their desc is not materialized, and the corresponding arena node is reclaimed by prev_node_by_key (free)
    pub(super) visited: bool,
    /// Composition-product modifier preserved when the subtree is skipped (content did not run — desc is None;
    /// but the build modifier argument may change (visual properties such as the offset/background passed in by the parent's rerun)
    /// — applied when materialization restores the Skip, so visuals do not stick to the old value (animated intermediate values do not render))
    pub(super) skip_modifier: Option<Modifier>,
    /// Layout direction (captured during composition — CompositionLocal is unreadable at materialization time)
    pub(super) direction: crate::layout::LayoutDirection,
    /// Container policy saved on Skip (passed in from outside — content did not run but the policy is available,
    /// so materialization degrade/restore avoids a missing policy measuring 0 size)
    pub(super) skip_policy: Option<Box<dyn MeasurePolicy>>,
    /// This slot IS the storage root of movable content #id — Compose's `movableContentOf`.
    ///
    /// The content's slots live here, OUTSIDE the tree, so the branch that invokes the content can
    /// disappear without taking the content's `remember`ed state with it. A container that ends its
    /// group without visiting a child drops that child (`end_restartable_group`), which is exactly
    /// what loses the state today — putting the content in a store keeps it out of harm's way.
    pub(super) movable_store: Option<u64>,
    /// Movable content #id is composed HERE. This slot holds nothing of its own: the descriptor walk
    /// inlines the store's subtree in its place, so the content's nodes are parented by whoever
    /// invokes it, while its slots (and so its state) live in the store.
    pub(super) movable_ref: Option<u64>,
    /// Lifecycle callbacks owned by this slot, keyed like `remembered` so a recomposition
    /// REPLACES rather than stacks. Collected when the slot goes away and run at the pass's commit
    /// drain (a wholesale `Drop` runs them directly — the queue is gone by then). This is what lets an
    /// effect clean up without materializing a layout node to carry the callback.
    ///
    /// A `Vec` and not a `HashMap`: the order these run in is part of the contract. Compose runs
    /// `onForgotten` in reverse order of registration, so a callback that was set up last is torn
    /// down first; a hash map answered in bucket order, which meant the relative order of two
    /// dependent effects was effectively random.
    /// `(slot_key, last_used_pass, callback)` in registration order.
    pub(super) forget: Vec<(u64, u64, Box<dyn FnOnce() + Send>)>,
}

impl Drop for Slot {
    /// The removal path with no collector: a slot can be dropped wholesale — the whole `Composer`
    /// going away, a `movable_store` entry removed, a `retain` in `end_scope` — and none of those
    /// go through `truncate_children`. `LayoutNode` has the same `Drop` for the same reason, and
    /// losing it here was a real leak: a `remember_infinite_transition`'s ids stayed in the global
    /// animation table after its composer was dropped (measured 1 -> 0 before the migration, 1 -> 1
    /// after it).
    ///
    /// The explicit sites drain `forget` before dropping, so this fires only for the paths they do
    /// not cover, and never twice.
    fn drop(&mut self) {
        for (_, _, f) in self.forget.drain(..).rev() {
            f();
        }
    }
}

impl Slot {
    pub(super) fn new(key: u64) -> Self {
        Self {
            key,
            remembered: RememberedStore::Empty,
            children: Vec::new(),
            dirty: true,       // a newly created slot is always dirty (it must execute on the first pass)
            children_count: 1, // itself
            is_scope: false,
            params: Vec::new(),
            desc: None,
            visited: true, // created this frame, so active this frame
            skip_modifier: None,
            skip_policy: None,
            movable_store: None,
            movable_ref: None,
            forget: Vec::new(),
            direction: crate::layout::LayoutDirection::Ltr,
        }
    }

    pub(super) fn remember<T: Clone + 'static>(
        &mut self,
        slot_key: u64,
        pass: u64,
        init: impl FnOnce() -> State<T>,
        undo: Option<(&mut LazySlotTarget<'_>, &mut Vec<SlotUndo>)>,
    ) -> State<T> {
        if let Some((used_pass, existing)) = self.remembered.get_mut(slot_key)
            && let Some(state) = existing.downcast_ref::<State<T>>()
        {
            if *used_pass != pass {
                if let Some((target, log)) = undo {
                    log.push(SlotUndo::RememberPass {
                        target: target.get(),
                        slot_key,
                        prev_pass: *used_pass,
                    });
                }
                *used_pass = pass;
            }
            return state.clone();
        }
        let state = init();
        let prev = self
            .remembered
            .insert(slot_key, (pass, Box::new(state.clone())));
        if let Some((target, log)) = undo {
            match prev {
                Some(prev) => log.push(SlotUndo::RememberReplaced {
                    target: target.get(),
                    slot_key,
                    prev,
                }),
                None => log.push(SlotUndo::RememberInserted {
                    target: target.get(),
                    slot_key,
                }),
            }
        }
        state
    }

    pub(super) fn remember_handle<H: Clone + 'static>(
        &mut self,
        slot_key: u64,
        pass: u64,
        init: impl FnOnce() -> H,
        undo: Option<(&mut LazySlotTarget<'_>, &mut Vec<SlotUndo>)>,
    ) -> H {
        if let Some((used_pass, existing)) = self.remembered.get_mut(slot_key)
            && let Some(handle) = existing.downcast_ref::<H>()
        {
            if *used_pass != pass {
                if let Some((target, log)) = undo {
                    log.push(SlotUndo::RememberPass {
                        target: target.get(),
                        slot_key,
                        prev_pass: *used_pass,
                    });
                }
                *used_pass = pass;
            }
            return handle.clone();
        }
        let handle = init();
        let prev = self
            .remembered
            .insert(slot_key, (pass, Box::new(handle.clone())));
        if let Some((target, log)) = undo {
            match prev {
                Some(prev) => log.push(SlotUndo::RememberReplaced {
                    target: target.get(),
                    slot_key,
                    prev,
                }),
                None => log.push(SlotUndo::RememberInserted {
                    target: target.get(),
                    slot_key,
                }),
            }
        }
        handle
    }

    /// Drop remembered values and queue `remember_on_forget` callbacks not touched in `pass`.
    /// Forgotten callbacks are emitted in reverse registration order, matching Compose.
    pub(super) fn sweep_unused(
        &mut self,
        pass: u64,
        out: &mut Vec<Box<dyn FnOnce() + Send>>,
        undo: Option<(&mut LazySlotTarget<'_>, &mut Vec<SlotUndo>)>,
    ) {
        if let Some((target, log)) = undo {
            if self.remembered.has_unused(pass) {
                let entries = self.remembered.take_unused(pass);
                log.push(SlotUndo::RememberRemoved {
                    target: target.get(),
                    entries,
                });
            }
            if self.forget.iter().any(|(_, used_pass, _)| *used_pass != pass) {
                let mut kept = Vec::with_capacity(self.forget.len());
                let mut removed = Vec::new();
                for (idx, entry) in self.forget.drain(..).enumerate() {
                    if entry.1 == pass {
                        kept.push(entry);
                    } else {
                        removed.push((idx, entry));
                    }
                }
                self.forget = kept;
                log.push(SlotUndo::ForgetRemoved {
                    target: target.get(),
                    entries: removed,
                });
            }
            return;
        }
        self.remembered.retain_pass(pass);
        if self.forget.iter().any(|(_, used_pass, _)| *used_pass != pass) {
            let mut kept = Vec::with_capacity(self.forget.len());
            let mut dropped = Vec::new();
            for entry in self.forget.drain(..) {
                if entry.1 == pass {
                    kept.push(entry);
                } else {
                    dropped.push(entry.2);
                }
            }
            self.forget = kept;
            out.extend(dropped.into_iter().rev());
        }
    }

    /// Prune child slots not visited during this entered pass, collecting their forget callbacks.
    pub(super) fn prune_unvisited_children(
        &mut self,
        out: &mut Vec<Box<dyn FnOnce() + Send>>,
        undo: Option<(&mut LazySlotTarget<'_>, &mut Vec<SlotUndo>)>,
    ) {
        if let Some((target, log)) = undo {
            if self.children.iter().any(|child| !child.visited) {
                let mut kept = Vec::with_capacity(self.children.len());
                for (idx, child) in self.children.drain(..).enumerate() {
                    if child.visited {
                        kept.push(child);
                    } else {
                        log.push(SlotUndo::PrunedChild {
                            parent: target.get(),
                            idx,
                            slot: child,
                        });
                    }
                }
                self.children = kept;
            }
            return;
        }
        if self.children.iter().any(|child| !child.visited) {
            let mut kept = Vec::with_capacity(self.children.len());
            for child in self.children.drain(..) {
                if child.visited {
                    kept.push(child);
                } else {
                    SlotTable::collect_forgets(child, out);
                }
            }
            self.children = kept;
        }
    }
}

/// Restartable-group status — returned by start_restartable_group()
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum GroupStatus {
    /// The subtree is fully clean → skip the content closure, replay the slot structure
    Skip,
    /// The subtree has changes → run the closure normally
    Enter,
}

/// Slot status — returned by start_slot()
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum SlotStatus {
    /// The slot is identical to the previous frame and not marked dirty → the subtree rebuild can be skipped
    Clean,
    /// The slot is identical to the previous frame but marked dirty → needs re-measuring
    Dirty,
}

/// The slot table — the composition tree's internal data structure (nested tree)
pub(crate) struct SlotTable {
    pub(super) path: Vec<usize>,
    pub(super) root_slot: Slot,
    pub(super) child_counters: Vec<usize>,
    /// The slot subtrees of movable content, by id — Compose's movable content store. They are NOT
    /// in the tree: the invocation site holds a `movable_ref` slot and the descriptor walk inlines
    /// the store's subtree there, so the content survives its branch going away.
    movable_store: std::collections::HashMap<u64, Slot>,
    /// Which store is being composed right now, if any. While this is set, `current_slot` addresses
    /// the store instead of `root_slot`, so `remember`/`changed`/`start_slot` need no special case
    /// inside movable content.
    pub(super) movable_composing: Option<u64>,
    /// The `path` while a store is being composed — saved on entry because the content's indices are
    /// relative to its own root, not to the invocation site.
    movable_saved_path: Vec<usize>,
    /// The `child_counters` while a store is being composed — the content's positions are its own.
    movable_saved_counters: Vec<usize>,
    /// Frame of the last invocation, used to reject unsupported duplicate placement explicitly.
    /// Compose supports multiple independent placements; this minimal API requires distinct handles.
    movable_frame: crate::layout::node::SlotKeyMap<u64>,
    /// The frame number `movable_frame` is compared against; `Composer::compose` sets it.
    pub(super) frame_no: u64,
    /// The slot key active during the current compose (used for State→Slot dirty marking)
    pub(super) active_slot_key: u64,
    /// The set of slot keys marked dirty by State changes
    dirty_keys: crate::layout::node::SlotKeySet,
    /// Cleanup callbacks whose slots went away during this pass. They run when the pass commits,
    /// not in the middle of it: a callback is user code, and a user write during composition would
    /// feed the very pass that is tearing it down.
    deferred_forgets: Vec<Box<dyn FnOnce() + Send>>,
    /// Active compose transaction flag and move-only undo log for rolling back slot mutations.
    tx_active: bool,
    undo_log: Vec<SlotUndo>,
}

#[derive(Clone)]
enum SlotTarget {
    Root(Vec<usize>),
    Movable { id: u64, path: Vec<usize> },
}

/// Defers cloning `SlotTable::path` until an undo entry is actually emitted.
struct LazySlotTarget<'a> {
    movable: Option<u64>,
    path: &'a [usize],
    cached: Option<SlotTarget>,
}

impl<'a> LazySlotTarget<'a> {
    fn new(movable: Option<u64>, path: &'a [usize]) -> Self {
        Self { movable, path, cached: None }
    }

    fn get(&mut self) -> SlotTarget {
        self.cached
            .get_or_insert_with(|| match self.movable {
                Some(id) => SlotTarget::Movable {
                    id,
                    path: self.path.to_vec(),
                },
                None => SlotTarget::Root(self.path.to_vec()),
            })
            .clone()
    }
}

enum SlotUndo {
    PushedChild { parent: SlotTarget, idx: usize },
    TruncatedChildren { parent: SlotTarget, slots: Vec<Slot> },
    ReorderedChild { parent: SlotTarget, from: usize, to: usize },
    PrunedChild { parent: SlotTarget, idx: usize, slot: Slot },
    SlotMeta {
        target: SlotTarget,
        key: u64,
        dirty: bool,
        visited: bool,
        is_scope: bool,
        movable_ref: Option<u64>,
    },
    ChildrenCount { target: SlotTarget, prev: usize },
    RememberInserted { target: SlotTarget, slot_key: u64 },
    RememberPass { target: SlotTarget, slot_key: u64, prev_pass: u64 },
    RememberReplaced { target: SlotTarget, slot_key: u64, prev: (u64, Box<dyn Any>) },
    RememberRemoved { target: SlotTarget, entries: Vec<(u64, (u64, Box<dyn Any>))> },
    ForgetInserted { target: SlotTarget, slot_key: u64 },
    ForgetReplaced { target: SlotTarget, idx: usize, prev: (u64, u64, Box<dyn FnOnce() + Send>) },
    ForgetRemoved { target: SlotTarget, entries: Vec<(usize, (u64, u64, Box<dyn FnOnce() + Send>))> },
    MovableStoreInserted { id: u64 },
    MovableStoreRemoved { id: u64, slot: Slot },
    MovableFramePrev { id: u64, prev: Option<u64> },
    ClearedMovableRef { target: SlotTarget, prev: u64 },
}

fn resolve_path_mut<'a>(
    root: &'a mut Slot,
    movable_store: &'a mut std::collections::HashMap<u64, Slot>,
    movable: Option<u64>,
    path: &[usize],
) -> &'a mut Slot {
    let mut slot = match movable {
        Some(id) => movable_store.get_mut(&id).unwrap_or(root),
        None => root,
    };
    for &i in path {
        slot = &mut slot.children[i];
    }
    slot
}

fn resolve_target_mut<'a>(
    root: &'a mut Slot,
    movable_store: &'a mut std::collections::HashMap<u64, Slot>,
    target: &SlotTarget,
) -> Option<&'a mut Slot> {
    let (mut slot, path) = match target {
        SlotTarget::Root(path) => (root, path.as_slice()),
        SlotTarget::Movable { id, path } => (movable_store.get_mut(id)?, path.as_slice()),
    };
    for &idx in path {
        slot = slot.children.get_mut(idx)?;
    }
    Some(slot)
}

impl Drop for SlotTable {
    /// A composer that is dropped — or unwound from a panicking pass — still owes the cleanups it
    /// queued; the queue is the only path to them at that point.
    fn drop(&mut self) {
        for entry in self.undo_log.drain(..) {
            if let SlotUndo::ForgetRemoved { entries, .. } = entry {
                for (_, (_, _, forget)) in entries.into_iter().rev() {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(forget));
                }
            }
        }
        for forget in self.deferred_forgets.drain(..) {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(forget));
        }
    }
}

pub(super) struct SlotTableRuntimeSnapshot {
    pub(super) path: Vec<usize>,
    pub(super) child_counters: Vec<usize>,
    pub(super) active_slot_key: u64,
    dirty_keys: crate::layout::node::SlotKeySet,
    frame_no: u64,
    pub(super) movable_composing: Option<u64>,
    movable_saved_path: Vec<usize>,
    movable_saved_counters: Vec<usize>,
}

pub(super) struct ClaimCtx<'a> {
    arena: &'a crate::layout::node::NodeArena,
    prev: &'a mut crate::layout::node::NodeIndex,
    reused: &'a mut crate::layout::node::NodeMarks,
    /// Indices marked by the claim currently being verified. Merged into `reused` only once the whole
    /// subtree verified, so a mismatch leaves nothing behind.
    scratch: crate::layout::node::NodeMarks,
    /// Every index this frame's claims have taken, across all of them. The index walk drops these
    /// from `prev_node_by_key` ONCE per frame at the end — doing it per claim would make a list of N
    /// small skipped rows cost N scans of an N-entry map (measured: the one-row update went from
    /// 2023 µs to 3064 µs before this was hoisted out).
    claimed_frame: crate::layout::node::NodeMarks,
    /// Subtrees claimed in place during this walk, and subtrees whose claim was REJECTED because the
    /// arena did not match (test-visible through `Composer::skip_claims` / `skip_claim_bails`).
    claims: usize,
    bails: usize,
}

fn can_patch_label(node: &crate::layout::node::LayoutNode, desc: &NodeDesc) -> bool {
    node.has_text_content
        && desc.clear_registrar
        && node.layout_direction == desc.direction
        && desc.on_remove.is_none()
        && desc.registrar.is_none()
        && desc.focus_color.is_none()
        && desc.composing_color.is_none()
        && desc.cursor_index.is_none()
        && desc.cursor_visible.is_none()
        && desc.cursor_visible_visual.is_none()
        && desc.cursor_callback.is_none()
        && desc.display_focused.is_none()
        && desc.ime_callback.is_none()
        && desc.ime_edit_callback.is_none()
        && desc.composing_range.is_none()
        && node.on_remove.is_none()
        && node.registrar.borrow().is_none()
        && node.ime_callback.borrow().is_none()
        && node.ime_edit_callback.borrow().is_none()
        && node.cursor_callback.borrow().is_none()
        && node.cursor_visible_visual.is_none()
        && crate::runtime::materialize::plain_label(&desc.modifier)
        && crate::runtime::materialize::plain_label(&node.modifier)
}

/// Borrow the visited output first. A late mismatch must leave all payloads
/// available to the structural collector, including those before a moved key.
fn collect_leaf_slots<'a>(
    slots: &'a mut [Slot],
    owner: &crate::layout::node::LayoutNode,
    ctx: &ClaimCtx,
    leaves: &mut Vec<&'a mut Option<NodeDesc>>,
) -> Option<()> {
    for slot in slots.iter_mut().filter(|slot| slot.visited) {
        if slot.movable_ref.is_some() {
            return None;
        }
        if slot.is_scope && slot.desc.is_none() {
            collect_leaf_slots(&mut slot.children, owner, ctx, leaves)?;
            continue;
        }
        let desc = slot.desc.as_ref()?;
        let &idx = owner.children.get(leaves.len())?;
        let nodes = &ctx.arena.nodes;
        if desc.policy.is_some()
            || !slot.children.is_empty()
            || ctx.prev.get(&desc.key)?.resolve_slot(nodes, desc.key)? != idx
        {
            return None;
        }
        let node = &nodes[idx];
        if node.parent_id != Some(owner.id)
            || !node.children.is_empty()
            || node.measure_policy.is_some()
            || node.subcomposed_child.is_some()
            || node.subcomposed
            || node.paint != crate::layout::node::PaintDisposition::InTree
        {
            return None;
        }
        leaves.push(&mut slot.desc);
    }
    Some(())
}

/// Retain links only after checking every position. The general descriptors and
/// sparse label patches share the original order through the child position.
fn collect_leaf_updates(
    slots: &mut [Slot],
    parent: &mut crate::runtime::materialize::DescNode,
    ctx: &mut ClaimCtx,
) -> Option<()> {
    use crate::runtime::materialize::LeafUpdate;

    if slots.is_empty() {
        return None;
    }
    let nodes = &ctx.arena.nodes;
    let idx = ctx.prev.get(&parent.key)?.resolve_slot(nodes, parent.key)?;
    let owner = &nodes[idx];
    if owner.children.is_empty() || owner.subcomposed || owner.subcomposed_child.is_some() {
        return None;
    }
    let mut leaves = Vec::new();
    collect_leaf_slots(slots, owner, ctx, &mut leaves)?;
    if leaves.len() != owner.children.len() {
        return None;
    }

    let mut updates = Vec::new();
    for (slot, &idx) in leaves.into_iter().zip(&owner.children) {
        let desc = slot.take().expect("validated leaf payload");
        let node = &nodes[idx];
        if !can_patch_label(node, &desc) {
            parent.children.push(desc.into_tree_node());
            updates.push(LeafUpdate::General(idx));
            continue;
        }
        ctx.prev.remove(&desc.key);
        ctx.reused.insert(idx);
        let changed = !node.modifier.param_eq(&desc.modifier);
        let color = desc.selection_color.filter(|&c| c != node.selection_color.get());
        if changed || desc.dirty || color.is_some() {
            updates.push(LeafUpdate::Label {
                idx,
                modifier: changed.then_some(desc.modifier),
                dirty: desc.dirty,
                color,
            });
        }
    }
    parent.leaf_updates = Some(updates);
    Some(())
}

impl SlotTable {
    pub(super) fn runtime_snapshot(&self) -> SlotTableRuntimeSnapshot {
        SlotTableRuntimeSnapshot {
            path: self.path.clone(),
            child_counters: self.child_counters.clone(),
            active_slot_key: self.active_slot_key,
            dirty_keys: self.dirty_keys.clone(),
            frame_no: self.frame_no,
            movable_composing: self.movable_composing,
            movable_saved_path: self.movable_saved_path.clone(),
            movable_saved_counters: self.movable_saved_counters.clone(),
        }
    }

    pub(super) fn restore_runtime(&mut self, snapshot: SlotTableRuntimeSnapshot) {
        self.path = snapshot.path;
        self.child_counters = snapshot.child_counters;
        self.active_slot_key = snapshot.active_slot_key;
        self.dirty_keys = snapshot.dirty_keys;
        self.frame_no = snapshot.frame_no;
        self.movable_composing = snapshot.movable_composing;
        self.movable_saved_path = snapshot.movable_saved_path;
        self.movable_saved_counters = snapshot.movable_saved_counters;
    }

    pub(super) fn begin_tx(&mut self) {
        debug_assert!(!self.tx_active && self.undo_log.is_empty(), "nested slot_table tx");
        self.tx_active = true;
    }

    pub(super) fn commit_tx(&mut self) {
        self.tx_active = false;
        let log = std::mem::take(&mut self.undo_log);
        for entry in log {
            match entry {
                SlotUndo::TruncatedChildren { slots, .. } => {
                    for dropped in slots {
                        SlotTable::collect_forgets(dropped, &mut self.deferred_forgets);
                    }
                }
                SlotUndo::PrunedChild { slot, .. } | SlotUndo::MovableStoreRemoved { slot, .. } => {
                    SlotTable::collect_forgets(slot, &mut self.deferred_forgets);
                }
                SlotUndo::ForgetRemoved { entries, .. } => {
                    self.deferred_forgets
                        .extend(entries.into_iter().rev().map(|(_, (_, _, f))| f));
                }
                _ => {}
            }
        }
    }

    pub(super) fn rollback_tx(&mut self) {
        self.tx_active = false;
        let log = std::mem::take(&mut self.undo_log);
        for entry in log.into_iter().rev() {
            match entry {
                SlotUndo::PushedChild { parent, idx } => {
                    if let Some(slot) = resolve_target_mut(&mut self.root_slot, &mut self.movable_store, &parent)
                        && idx < slot.children.len()
                    {
                        slot.children.remove(idx);
                    }
                }
                SlotUndo::TruncatedChildren { parent, slots } => {
                    if let Some(slot) = resolve_target_mut(&mut self.root_slot, &mut self.movable_store, &parent) {
                        slot.children.extend(slots);
                    }
                }
                SlotUndo::ReorderedChild { parent, from, to } => {
                    if let Some(slot) = resolve_target_mut(&mut self.root_slot, &mut self.movable_store, &parent)
                        && to < slot.children.len()
                        && from < slot.children.len()
                    {
                        let moved = slot.children.remove(to);
                        slot.children.insert(from, moved);
                    }
                }
                SlotUndo::PrunedChild { parent, idx, slot: restored } => {
                    if let Some(parent_slot) = resolve_target_mut(&mut self.root_slot, &mut self.movable_store, &parent) {
                        parent_slot.children.insert(idx.min(parent_slot.children.len()), restored);
                    }
                }
                SlotUndo::SlotMeta { target, key, dirty, visited, is_scope, movable_ref } => {
                    if let Some(slot) = resolve_target_mut(&mut self.root_slot, &mut self.movable_store, &target) {
                        slot.key = key;
                        slot.dirty = dirty;
                        slot.visited = visited;
                        slot.is_scope = is_scope;
                        slot.movable_ref = movable_ref;
                    }
                }
                SlotUndo::ChildrenCount { target, prev } => {
                    if let Some(slot) = resolve_target_mut(&mut self.root_slot, &mut self.movable_store, &target) {
                        slot.children_count = prev;
                    }
                }
                SlotUndo::RememberInserted { target, slot_key } => {
                    if let Some(slot) = resolve_target_mut(&mut self.root_slot, &mut self.movable_store, &target) {
                        slot.remembered.remove(slot_key);
                    }
                }
                SlotUndo::RememberPass { target, slot_key, prev_pass } => {
                    if let Some(slot) = resolve_target_mut(&mut self.root_slot, &mut self.movable_store, &target)
                        && let Some((used_pass, _)) = slot.remembered.get_mut(slot_key)
                    {
                        *used_pass = prev_pass;
                    }
                }
                SlotUndo::RememberReplaced { target, slot_key, prev } => {
                    if let Some(slot) = resolve_target_mut(&mut self.root_slot, &mut self.movable_store, &target) {
                        slot.remembered.insert(slot_key, prev);
                    }
                }
                SlotUndo::RememberRemoved { target, entries } => {
                    if let Some(slot) = resolve_target_mut(&mut self.root_slot, &mut self.movable_store, &target) {
                        for (k, v) in entries {
                            slot.remembered.insert(k, v);
                        }
                    }
                }
                SlotUndo::ForgetInserted { target, slot_key } => {
                    if let Some(slot) = resolve_target_mut(&mut self.root_slot, &mut self.movable_store, &target)
                        && let Some(pos) = slot.forget.iter().rposition(|(k, _, _)| *k == slot_key)
                    {
                        slot.forget.remove(pos);
                    }
                }
                SlotUndo::ForgetReplaced { target, idx, prev } => {
                    if let Some(slot) = resolve_target_mut(&mut self.root_slot, &mut self.movable_store, &target)
                        && idx < slot.forget.len()
                    {
                        slot.forget[idx] = prev;
                    }
                }
                SlotUndo::ForgetRemoved { target, entries } => {
                    if let Some(slot) = resolve_target_mut(&mut self.root_slot, &mut self.movable_store, &target) {
                        for (idx, entry) in entries {
                            slot.forget.insert(idx.min(slot.forget.len()), entry);
                        }
                    }
                }
                SlotUndo::MovableStoreInserted { id } => {
                    self.movable_store.remove(&id);
                }
                SlotUndo::MovableStoreRemoved { id, slot } => {
                    self.movable_store.insert(id, slot);
                }
                SlotUndo::MovableFramePrev { id, prev } => {
                    match prev {
                        Some(frame) => {
                            self.movable_frame.insert(id, frame);
                        }
                        None => {
                            self.movable_frame.remove(&id);
                        }
                    }
                }
                SlotUndo::ClearedMovableRef { target, prev } => {
                    if let Some(slot) = resolve_target_mut(&mut self.root_slot, &mut self.movable_store, &target) {
                        slot.movable_ref = Some(prev);
                    }
                }
            }
        }
    }

    fn current_target(&self) -> SlotTarget {
        match self.movable_composing {
            Some(id) => SlotTarget::Movable { id, path: self.path.clone() },
            None => SlotTarget::Root(self.path.clone()),
        }
    }

    pub(super) fn new() -> Self {
        Self {
            path: Vec::new(),
            root_slot: Slot::new(0),
            child_counters: vec![0],
            movable_store: std::collections::HashMap::new(),
            deferred_forgets: Vec::new(),
            tx_active: false,
            undo_log: Vec::new(),
            movable_composing: None,
            movable_saved_path: Vec::new(),
            movable_saved_counters: Vec::new(),
            movable_frame: crate::layout::node::SlotKeyMap::default(),
            frame_no: 0,
            active_slot_key: 0,
            dirty_keys: crate::layout::node::SlotKeySet::default(),
        }
    }

    pub(super) fn current_slot(&mut self) -> &mut Slot {
        // Inside movable content the tree is the STORE, not the root: the content's slots live there
        // so that the branch invoking it can vanish without taking its state along.
        if let Some(id) = self.movable_composing {
            let store = self
                .movable_store
                .get_mut(&id)
                .expect("a store exists for the content being composed");
            let mut slot = store;
            for &idx in &self.path {
                slot = &mut slot.children[idx];
            }
            return slot;
        }
        let mut slot = &mut self.root_slot;
        for &idx in &self.path {
            slot = &mut slot.children[idx];
        }
        slot
    }

    /// Position hash (the seq component of enter_stmt): **the fnv of the full child_counters chain** —
    /// a row-container statement (inside a loop) has chain = [..., parent layer, iteration position]; a statement chain inside a content closure =
    /// [..., row index, position within row] — different row instances have different chains (different parent index) → seq
    /// distinguishes them. start_slot runs unconditionally every frame (Skip frames too) → the chain is stable across frames (position,
    /// not execution count — replaces the old STMT_SEQ, so alternating Skip/Enter while scrolling no longer drifts).
    /// Hash of the slot counter chain below `entry_depth` (inside an explicit `ctx.key` scope).
    /// Returns `None` at the `ctx.key` boundary itself so outer sibling reordering does not alter
    /// the keyed item's own identity, while sibling subtrees inside it stay isolated even when an
    /// earlier sibling skips and a later sibling enters.
    pub(super) fn relative_position(&self, entry_depth: usize) -> Option<u64> {
        if entry_depth >= self.child_counters.len() {
            return None;
        }
        let mut h: u64 = 0xcbf29ce484222325;
        for &c in &self.child_counters[entry_depth..] {
            h ^= c as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        Some(h)
    }

    pub(crate) fn sibling_position(&self) -> u32 {
        let mut start = 0;
        if let Some(id) = self.movable_composing {
            let mut slot = &self.movable_store[&id];
            for (depth, &index) in self.path.iter().enumerate() {
                slot = &slot.children[index];
                if slot.is_scope {
                    start = depth + 1;
                }
            }
        }
        // Compiler scopes inside a placement already own stable identities. Their statement positions
        // are local to that scope, not to the ordinal at which the scope was called in the store.
        let mut h: u64 = 0xcbf29ce484222325;
        for &c in &self.child_counters[start..] {
            h ^= c as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h as u32
    }

    /// The key of the currently active slot (used for the overlay anchor)
    pub(super) fn active_slot_key(&self) -> u64 {
        self.active_slot_key
    }

    /// The slot key of the "previous already-composed sibling" in the current scope (used for the Popup anchor: mirrors where Compose's
    /// Popup sits in the parent layout). Indexed by this frame's child_counters — children.last() must not be used:
    /// in a recomposition frame the previous frame's trailing siblings have not been truncated yet, which would anchor the wrong node.
    /// Returns None when there is no previous sibling (the caller falls back to window alignment).
    pub(super) fn prev_sibling_slot_key(&self) -> Option<u64> {
        let idx = *self.child_counters.last().unwrap_or(&0);
        if idx == 0 {
            return None;
        }
        let mut slot = match self.movable_composing {
            Some(id) => self.movable_store.get(&id)?,
            None => &self.root_slot,
        };
        for &i in &self.path {
            slot = &slot.children[i];
        }
        slot.children.get(idx - 1).map(|c| c.key)
    }

    /// Hands `incoming` to the current slot and returns what the slot held before.
    ///
    /// The exchange (rather than an assignment) is what recycles: the returned vector goes back to
    /// `Composer::pending_params`, where the next `changed` calls overwrite its boxes in place
    /// (`ParamValue::set_from_any`) instead of allocating new ones.
    pub(super) fn replace_current_params(
        &mut self,
        mut incoming: Vec<Box<dyn ParamValue>>,
    ) -> Vec<Box<dyn ParamValue>> {
        std::mem::swap(&mut self.current_slot().params, &mut incoming);
        incoming
    }

    /// Set the current slot's node description (composition product — consumed at the materialization phase)
    pub(super) fn set_current_desc(&mut self, desc: Option<NodeDesc>) {
        self.current_slot().desc = desc;
    }

    /// The Skip path keeps the composition-product modifier (content did not run — desc=None; materialization
    /// applies the new modifier when restoring a skipped node — visual properties (offset/background) update with the parent's rerun)
    pub(super) fn set_skip_modifier(&mut self, modifier: Modifier) {
        self.current_slot().skip_modifier = Some(modifier);
    }

    /// The Skip branch captures the layout direction during composition (CompositionLocal is unreadable at materialization time)
    pub(super) fn set_skip_direction(&mut self, direction: crate::layout::LayoutDirection) {
        self.current_slot().direction = direction;
    }
    pub(super) fn set_skip_policy(&mut self, policy: Option<Box<dyn MeasurePolicy>>) {
        self.current_slot().skip_policy = policy;
    }

    /// Collect the materialization description tree: Slot tree → pure node tree (scopes are skipped — children are hoisted;
    /// slots in a skipped subtree carry a skip flag — restored from prev_node_by_key at materialization).
    /// Consumes the desc (take — policy/on_remove are moved out) — called during the materialization phase.
    /// visited semantics: active this frame (set true by start_slot; cleared by reset every frame) — leftovers from a
    /// structural fallback (visited false and not inside a skipped subtree) are not collected; a skipped subtree (visited false
    /// but belonging to a Skip group) is collected as a whole (skip flag — restored at materialization)
    ///
    /// A skipped subtree whose slots are all INERT (no desc left, no skip payload left) is claimed
    /// IN PLACE instead of being re-encoded: the walk verifies node-for-node that the arena already
    /// holds exactly this subtree, marks the nodes as reused, drops their keys from
    /// `prev_node_by_key` (so the compose tail does not recycle them), and emits ONE descriptor
    /// carrying the claimed index. See `try_claim_skipped_subtree` for why that is equivalent, and
    /// `docs/benchmarks.md` for what it is worth: at 800 rows an idle frame spent ~390 µs building
    /// and then walking a descriptor tree for a subtree where nothing had changed.
    pub(crate) fn collect_desc_tree(
        &mut self,
        out: &mut Vec<crate::runtime::materialize::DescNode>,
        arena: &crate::layout::node::NodeArena,
        prev: &mut crate::layout::node::NodeIndex,
        reused: &mut crate::layout::node::NodeMarks,
    ) -> (usize, usize, Option<crate::layout::node::NodeIndex>) {
        fn rec(
            slot: &mut Slot,
            out: &mut Vec<crate::runtime::materialize::DescNode>,
            in_skip: bool,
            depth: usize,
            ctx: &mut ClaimCtx,
            store: &mut std::collections::HashMap<u64, Slot>,
        ) {
            if !slot.visited && !in_skip {
                return;
            }
            // A live reference inlines its placement. When the invoking host skipped, replay the
            // stored tree as a skipped subtree; never revive an unvisited reference from an entered
            // host or an uncomposed tail from a placement whose body ran.
            if let Some(id) = slot.movable_ref {
                // Held out of the map across the walk so the recursion can keep its own `&mut` to the
                // store (movable content inside movable content is not supported, so nothing else can
                // reach for this same entry).
                let Some(mut content) = store.remove(&id) else {
                    return;
                };
                let replay = !content.visited;
                for child in &mut content.children {
                    rec(child, out, replay, depth + 1, ctx, store);
                }
                store.insert(id, content);
                return;
            }
            if let Some(desc) = slot.desc.take() {
                let mut node = desc.into_tree_node();
                if collect_leaf_updates(&mut slot.children, &mut node, ctx).is_none() {
                    for child in &mut slot.children {
                        rec(child, &mut node.children, false, depth + 1, ctx, store);
                    }
                }
                out.push(node);
            } else if !slot.is_scope {
                // Slots of a skipped subtree (content did not run — desc empty but not a scope):
                // the whole subtree is restored by key structure (restored from prev_node_by_key at materialization —
                // the previous frame's desc is not materialized — the subtree is kept as a whole, children re-attached)
                let claimed = SlotTable::try_claim_skipped_subtree(slot, ctx);
                let sm = slot.skip_modifier.take();
                let sp = slot.skip_policy.take();
                #[cfg(test)]
                crate::runtime::materialize::DESC_BUILDS.with(|n| n.set(n.get() + 1));
                let mut node = crate::runtime::materialize::DescNode {
                    key: slot.key,
                    skip: true,
                    claimed,
                    modifier: sm.clone().unwrap_or_default(),
                    // The container's own build ran (written by set_skip_modifier) → apply the new modifier;
                    // descendants (not executed inside the skipped subtree) → keep the cached node modifier (visuals not cleared)
                    preserve_modifier: sm.is_none(),
                    policy: sp,
                    on_remove: None,
                    dirty: false,
                    registrar: None,
                    clear_registrar: false,
                    focus_color: None,
                    selection_color: None,
                    composing_color: None,
                    cursor_index: None,
                    cursor_visible: None,
                    cursor_visible_visual: None,
                    cursor_callback: None,
                    display_focused: None,
                    ime_callback: None,
                    ime_edit_callback: None,
                    composing_range: None,
                    direction: slot.direction,
                    leaf_updates: None,
                    children: Vec::new(),
                };
                if claimed.is_none() {
                    for child in &mut slot.children {
                        rec(child, &mut node.children, true, depth + 1, ctx, store); // inside the skipped subtree: children follow the same rule (collected)
                    }
                }
                #[cfg(debug_assertions)]
                if std::env::var("WINIA_MAT_PROBE").is_ok() {
                    eprintln!(
                        "[collect] skip key={:x} kids={} claimed={:?}",
                        slot.key,
                        node.children.len(),
                        claimed
                    );
                }
                out.push(node);
            } else {
                // scope: not materialized — children hoisted to the nearest materialized parent (in_skip state preserved)
                for child in &mut slot.children {
                    rec(child, out, in_skip, depth + 1, ctx, store);
                }
            }
        }
        let mut ctx = ClaimCtx {
            arena,
            prev,
            reused,
            scratch: crate::layout::node::NodeMarks::default(),
            claimed_frame: crate::layout::node::NodeMarks::default(),
            claims: 0,
            bails: 0,
        };
        for child in &mut self.root_slot.children {
            rec(child, out, false, 0, &mut ctx, &mut self.movable_store);
        }
        // A single verified root covers every live slot when its distinct node count
        // matches the index. Move the map out of the removal path without cloning it.
        let whole_tree = out.len() == 1
            && out[0].claimed.is_some()
            && out[0].claimed == arena.root
            && ctx.claimed_frame.len() == ctx.prev.len();
        let retained = if whole_tree {
            Some(std::mem::take(ctx.prev))
        } else {
            if ctx.claims > 0 {
                let claimed = &ctx.claimed_frame;
                ctx.prev.retain(|_, handle| !claimed.contains(handle.index));
            }
            None
        };
        (ctx.claims, ctx.bails, retained)
    }

    /// Tries to keep a skipped subtree exactly where it already is.
    ///
    /// A skipped subtree is, by definition, one whose content did not run — so its slots still say
    /// what they said the last time it was built, and the arena already holds the result of building
    /// exactly that. Re-encoding it into descriptors and walking them back into the arena (the
    /// fallback this replaces) reproduces the tree node for node; measured at 800 rows, that cost
    /// ~390 µs of an idle frame (`docs/benchmarks.md`).
    ///
    /// The claim is only taken when it is provably a no-op beyond bookkeeping. That means every slot
    /// in the subtree must be INERT:
    ///
    /// * no `desc` (a live desc is this frame's content waiting to be applied, and the descriptor path
    ///   consumes it — `take()` — so skipping that would leave the slot in a different state),
    /// * no `skip_modifier` / `skip_policy` for anything but the root (the same `take()`
    ///   choreography: a descendant holding a payload would have it applied today and cleared).
    ///
    /// The root is exempt because its payload is what the caller carries on the descriptor anyway.
    /// With every slot inert, the fallback's per-node work reduces to: reuse the node, clear its
    /// children and re-add the same ones in the same order, keep the same modifier, keep the same
    /// dirty flag — all of which the arena already satisfies. What is left is the bookkeeping this
    /// does: mark the nodes (so the compose tail does not recycle them) and drop their keys from
    /// `prev_node_by_key`.
    ///
    /// Verification is node for node, not a count: at every level the arena node's children must be
    /// exactly the nodes the slot children claim, in order. That subsumes the shape check the
    /// fallback performs at skip boundaries (which exists so a structure change cannot resurrect a
    /// stale measurement — `docs/benchmarks.md` tells that story), and it is what makes "the arena
    /// already holds this subtree" a checked fact rather than an assumption. A mismatch claims
    /// nothing (the marks go to a scratch set that is merged only on success), so the caller's
    /// fallback starts from an untouched arena.
    ///
    /// The verification is not a formality — something DOES mutate the arena between the `layout` that
    /// fills `prev_node_by_key` and this walk: `app.rs` runs `poll_shared_flights()` after `layout()`,
    /// and a flight detachment unlinks nodes (`detach_source`'s `children.retain`). That is the window
    /// the child-order comparison above exists for, and `test_stale_arena_shape_makes_the_claim_bail`
    /// exercises it directly by swapping a container's children.
    ///
    /// **The walk has two jobs and both are load-bearing.** It verifies, and it MARKS every node of the
    /// subtree as reused — the compose tail then frees everything in `prev_node_by_key` that is not
    /// marked, and `free_node_skip` reads the same set. Skipping the walk (rather than just the
    /// comparisons) was tried as a measurement and corrupts the tree on the first idle frame: the
    /// unmarked descendants get recycled under the live subtree, come back as `LayoutNode::default()`
    /// with key 0, and `collect_node_keys` panics with `[dup-key]` on two nodes claiming that key. So
    /// "claim without walking" is not a cheaper claim; it is a broken one.
    pub(super) fn try_claim_skipped_subtree(slot: &Slot, ctx: &mut ClaimCtx) -> Option<usize> {
        let root = ctx.prev.get(&slot.key)?.index;
        ctx.scratch.clear();
        if !SlotTable::verify_claimed_node(slot, root, ctx) {
            ctx.bails += 1;
            return None;
        }
        // Committed: the subtree is the frame's tree, so the drain must not reclaim it (the index is
        // swept once, at the end of the walk) and every node in it counts as reused (the
        // shared-element detach reads this set).
        ctx.reused.merge(&ctx.scratch);
        ctx.claimed_frame.merge(&ctx.scratch);
        ctx.claims += 1;
        Some(root)
    }

    /// Marks `node_idx` as claimed and verifies it is the node `slot` materializes to, children
    /// included.
    pub(super) fn verify_claimed_node(slot: &Slot, node_idx: usize, ctx: &mut ClaimCtx) -> bool {
        if !ctx.scratch.insert(node_idx) {
            return false; // already claimed: a cycle, or two keys naming one node
        }
        let resolved = ctx.prev.get(&slot.key)
            .and_then(|h| h.resolve_slot(&ctx.arena.nodes, slot.key));
        if resolved != Some(node_idx) {
            return false;
        }
        let mut pos = 0usize;
        if !SlotTable::verify_claimed_children(
            &slot.children,
            &ctx.arena.nodes[node_idx].children,
            &mut pos,
            ctx,
        ) {
            return false;
        }
        pos == ctx.arena.nodes[node_idx].children.len()
    }

    /// Walks `slots` against `expected` — the arena children list of the node whose children they
    /// are — advancing `pos` once per materialized slot. Scopes materialize nothing and pass their
    /// children through, exactly as the descriptor walk hoists them.
    pub(super) fn verify_claimed_children(
        slots: &[Slot],
        expected: &[usize],
        pos: &mut usize,
        ctx: &mut ClaimCtx,
    ) -> bool {
        for slot in slots {
            if slot.desc.is_some() {
                // A live desc: the fallback applies it and consumes it. Not inert — bail.
                return false;
            }
            if slot.is_scope {
                if !SlotTable::verify_claimed_children(&slot.children, expected, pos, ctx) {
                    return false;
                }
                continue;
            }
            // A skipped group or an inert leaf. Only the ROOT may still hold a payload; anything
            // reached here is a descendant, so a payload means the fallback would apply it.
            if slot.skip_modifier.is_some() || slot.skip_policy.is_some() {
                return false;
            }
            let Some(&node_idx) = expected.get(*pos) else {
                return false; // the parent lists fewer children than the slots materialize
            };
            *pos += 1;
            if !SlotTable::verify_claimed_node(slot, node_idx, ctx) {
                return false;
            }
        }
        true
    }

    pub(super) fn start_slot(&mut self, key: u64) -> SlotStatus {
        let idx = *self.child_counters.last().unwrap_or(&0);
        self.active_slot_key = key;
        ACTIVE_SLOT_KEY.with(|c| c.set(key));
        let is_dirty = self.dirty_keys.remove(&key);
        // Lifecycle callbacks from slots this call drops; run at the END, once the tree and the
        // cursors are consistent again.
        let mut orphaned: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
        #[cfg(debug_assertions)]
        {
            if std::env::var("WINIA_SLOT_TRACE").is_ok() {
                eprintln!(
                    "[slot] key={} path={:?} dirty={}",
                    key >> 32,
                    self.path.clone(),
                    is_dirty
                );
            }
        }
        let parent = self.current_slot();
        #[cfg(debug_assertions)]
        {
            if std::env::var("WINIA_SLOT_TRACE").is_ok() {
                // Report the slot's OWN dirty flag as well as the key-set one: the two are different
                // sources (path marking vs a state write) and only their combination decides Skip.
                let slot_state = match parent.children.get(idx) {
                    Some(child) if child.key == key => format!("slot_dirty={}", child.dirty),
                    Some(child) => format!("slot_key_mismatch={:x}", child.key),
                    None => "no_slot".to_string(),
                };
                eprintln!(
                    "[slot] key={} idx={} parent_kids={} key_dirty={} {}",
                    key >> 32,
                    idx,
                    parent.children.len(),
                    is_dirty,
                    slot_state
                );
            }
        }

        // key match, or "same position" (high bits of key = same slot path hash) — Enter/Skip
        // counter drift does not change the position, so reuse by index (updating the key to stay in sync), avoiding a truncate
        // rebuild that would lose the slot's remembered State
        let same_position =
            idx < parent.children.len() && parent.children[idx].key >> 32 == key >> 32;
        // A key that sits LATER among the siblings is a reorder — an explicit `ctx.key` list that
        // moved an item, since statement order cannot change on its own. Rotate that slot into the
        // current position instead of truncating from here: truncating would drop every sibling
        // after `idx` and rebuild them, losing the `remember`ed state the key exists to preserve.
        // Measured before this: a two-entry keyed swap recreated both slots.
        //
        // The search only fires when the index does not already match (below), and only among this
        // parent's direct children, so the unkeyed path is untouched: two unkeyed siblings have
        // different statement keys and neither is ever found elsewhere.
        if !(idx < parent.children.len() && (parent.children[idx].key == key || same_position))
            && let Some(found) = parent.children.iter().position(|c| c.key == key)
            && found > idx
        {
            let moved = parent.children.remove(found);
            parent.children.insert(idx, moved);
            if self.tx_active {
                let parent_target = match self.movable_composing {
                    Some(id) => SlotTarget::Movable { id, path: self.path.clone() },
                    None => SlotTarget::Root(self.path.clone()),
                };
                self.undo_log.push(SlotUndo::ReorderedChild {
                    parent: parent_target,
                    from: found,
                    to: idx,
                });
            }
        }
        let tx_active = self.tx_active;
        let movable_composing = self.movable_composing;
        let parent = self.current_slot();
        if idx < parent.children.len() && (parent.children[idx].key == key || same_position) {
            let meta_fields = if tx_active
                && (parent.children[idx].key != key
                    || parent.children[idx].movable_ref.is_some()
                    || parent.children[idx].dirty
                    || is_dirty)
            {
                let child = &parent.children[idx];
                Some((child.key, child.dirty, child.visited, child.is_scope, child.movable_ref))
            } else {
                None
            };
            if let Some((mkey, mdirty, mvisited, mis_scope, mmovable_ref)) = meta_fields {
                let mut cpath = self.path.clone();
                cpath.push(idx);
                let target = match movable_composing {
                    Some(id) => SlotTarget::Movable { id, path: cpath },
                    None => SlotTarget::Root(cpath),
                };
                let meta = SlotUndo::SlotMeta {
                    target,
                    key: mkey,
                    dirty: mdirty,
                    visited: mvisited,
                    is_scope: mis_scope,
                    movable_ref: mmovable_ref,
                };
                self.undo_log.push(meta);
            }
            let parent = self.current_slot();
            parent.children[idx].key = key; // sync the latest key (the counter may drift)
            parent.children[idx].visited = true; // active this frame (the basis for materialization collection)
            // An ordinary scope/node can reuse a former reference position. Only begin_movable may
            // mark this visit as a reference; stale roles would replay an already removed payload.
            parent.children[idx].movable_ref = None;
            if !parent.children[idx].dirty && !is_dirty {
                self.path.push(idx);
                self.child_counters.last_mut().map(|c| *c += 1);
                self.child_counters.push(0);
                return SlotStatus::Clean;
            }
            parent.children[idx].dirty = false;
            self.path.push(idx);
        } else {
            #[cfg(debug_assertions)]
            if std::env::var("WINIA_SLOT_TRACE").is_ok() {
                let plen = parent.children.len();
                let pkey = parent.key;
                eprintln!(
                    "[slot-trunc] key={:x} parent={:x} idx={} len={}",
                    key, pkey, idx, plen
                );
            }
            // Dropped slots take their lifecycle callbacks with them; run them after the
            // structural change so a callback that composes nothing sees a consistent tree.
            if tx_active {
                let slots: Vec<Slot> = parent.children.drain(idx.min(parent.children.len())..).collect();
                let parent_target = match movable_composing {
                    Some(id) => SlotTarget::Movable { id, path: self.path.clone() },
                    None => SlotTarget::Root(self.path.clone()),
                };
                if !slots.is_empty() {
                    self.undo_log.push(SlotUndo::TruncatedChildren {
                        parent: parent_target.clone(),
                        slots,
                    });
                }
                let parent = self.current_slot();
                parent.children.push(Slot::new(key));
                parent.children.last_mut().unwrap().dirty = false;
                self.undo_log.push(SlotUndo::PushedChild {
                    parent: parent_target,
                    idx,
                });
            } else {
                orphaned = SlotTable::truncate_children(&mut parent.children, idx);
                parent.children.push(Slot::new(key));
                // Newly created slot: returning Dirty this frame means it already executed; consume the dirty flag immediately,
                // otherwise a leftover true would make a should-be-clean slot misjudge as Dirty next frame
                parent.children.last_mut().unwrap().dirty = false;
            }
            self.path.push(idx);
        }
        if let Some(last) = self.child_counters.last_mut() {
            *last += 1;
        }
        self.child_counters.push(0);
        // Queued, not run: `parent.children` and `self.path` are already in their new shape, and the
        // callbacks run at the commit drain once the pass is consistent.
        self.push_forgets(orphaned);
        SlotStatus::Dirty
    }

    pub(super) fn end_slot(&mut self) {
        // Compute the total number of slots in the subtree (itself + the sum of all child slots' children_count)
        let count = 1 + self
            .current_slot()
            .children
            .iter()
            .map(|c| c.children_count)
            .sum::<usize>();
        let prev = self.current_slot().children_count;
        if prev != count {
            if self.tx_active {
                let target = self.current_target();
                self.undo_log.push(SlotUndo::ChildrenCount { target, prev });
            }
            self.current_slot().children_count = count;
        }
        self.path.pop();
        self.child_counters.pop();
    }

    /// Register a lifecycle callback on the CURRENT slot, replacing any earlier one at the same
    /// key. It runs when the slot is dropped, never on a plain recomposition.
    pub(super) fn remember_on_forget(&mut self, slot_key: u64, f: Box<dyn FnOnce() + Send>) {
        let pass = self.frame_no;
        let wrapped: Box<dyn FnOnce() + Send> = Box::new(move || {
            // Teardown runs after the pass, while the next composition's dependency frame may be
            // active. A cleanup read must not subscribe the surviving tree to that State.
            let _no_deps = crate::runtime::state::begin_no_deps_frame();
            f();
        });
        // Replace in place, so a recomposition swaps the callback without moving it later in the
        // teardown order.
        let tx_active = self.tx_active;
        let target = tx_active.then(|| self.current_target());
        let slot = self.current_slot();
        if let Some(idx) = slot.forget.iter().position(|(key, _, _)| *key == slot_key) {
            let prev = std::mem::replace(&mut slot.forget[idx], (slot_key, pass, wrapped));
            if let Some(target) = target {
                self.undo_log.push(SlotUndo::ForgetReplaced { target, idx, prev });
            }
            return;
        }
        slot.forget.push((slot_key, pass, wrapped));
        if let Some(target) = target {
            self.undo_log.push(SlotUndo::ForgetInserted { target, slot_key });
        }
    }

    /// Drain a whole removed subtree's callbacks into `out`. Moves out of the slot rather than
    /// borrowing, because the caller drops the slot straight after.
    pub(super) fn collect_forgets(mut slot: Slot, out: &mut Vec<Box<dyn FnOnce() + Send>>) {
        // Reverse registration order: the last thing set up is the first torn down.
        out.extend(
            std::mem::take(&mut slot.forget)
                .into_iter()
                .rev()
                .map(|(_, _, f)| f),
        );
        for child in std::mem::take(&mut slot.children) {
            SlotTable::collect_forgets(child, out);
        }
    }

    /// Truncate `children` to `len`, handing back the callbacks owned by whatever was dropped.
    /// Every place that drops slots goes through here, so a `remember_on_forget` callback can
    /// never leak just because a branch took a different shape.
    pub(super) fn truncate_children(
        children: &mut Vec<Slot>,
        len: usize,
    ) -> Vec<Box<dyn FnOnce() + Send>> {
        let mut out = Vec::new();
        for dropped in children.drain(len.min(children.len())..) {
            SlotTable::collect_forgets(dropped, &mut out);
        }
        out
    }

    pub(super) fn remember<T: Clone + 'static>(
        &mut self,
        slot_key: u64,
        init: impl FnOnce() -> State<T>,
    ) -> State<T> {
        let pass = self.frame_no;
        if self.tx_active {
            let path = std::mem::take(&mut self.path);
            let movable = self.movable_composing;
            let mut target = LazySlotTarget::new(movable, &path);
            let mut undo_log = std::mem::take(&mut self.undo_log);
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let slot = resolve_path_mut(&mut self.root_slot, &mut self.movable_store, movable, &path);
                slot.remember(slot_key, pass, init, Some((&mut target, &mut undo_log)))
            }));
            self.path = path;
            self.undo_log = undo_log;
            match res {
                Ok(out) => out,
                Err(payload) => std::panic::resume_unwind(payload),
            }
        } else {
            self.current_slot().remember(slot_key, pass, init, None)
        }
    }

    pub(super) fn remember_handle<H: Clone + 'static>(
        &mut self,
        slot_key: u64,
        init: impl FnOnce() -> H,
    ) -> H {
        let pass = self.frame_no;
        if self.tx_active {
            let path = std::mem::take(&mut self.path);
            let movable = self.movable_composing;
            let mut target = LazySlotTarget::new(movable, &path);
            let mut undo_log = std::mem::take(&mut self.undo_log);
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let slot = resolve_path_mut(&mut self.root_slot, &mut self.movable_store, movable, &path);
                slot.remember_handle(slot_key, pass, init, Some((&mut target, &mut undo_log)))
            }));
            self.path = path;
            self.undo_log = undo_log;
            match res {
                Ok(out) => out,
                Err(payload) => std::panic::resume_unwind(payload),
            }
        } else {
            self.current_slot().remember_handle(slot_key, pass, init, None)
        }
    }

    /// Sweep unused remembered entries and forget callbacks on the current entered slot.
    pub(super) fn sweep_current_slot(&mut self) {
        let pass = self.frame_no;
        let mut orphaned = Vec::new();
        if self.tx_active {
            let path = std::mem::take(&mut self.path);
            let movable = self.movable_composing;
            let mut target = LazySlotTarget::new(movable, &path);
            let mut undo_log = std::mem::take(&mut self.undo_log);
            let slot = resolve_path_mut(&mut self.root_slot, &mut self.movable_store, movable, &path);
            slot.sweep_unused(pass, &mut orphaned, Some((&mut target, &mut undo_log)));
            self.path = path;
            self.undo_log = undo_log;
        } else {
            self.current_slot().sweep_unused(pass, &mut orphaned, None);
        }
        self.push_forgets(orphaned);
    }

    /// Prune unvisited children and sweep unused remembered entries on the current entered slot.
    pub(super) fn finish_entered_slot(&mut self) {
        let pass = self.frame_no;
        let mut orphaned = Vec::new();
        if self.tx_active {
            let path = std::mem::take(&mut self.path);
            let movable = self.movable_composing;
            let mut target = LazySlotTarget::new(movable, &path);
            let mut undo_log = std::mem::take(&mut self.undo_log);
            let slot = resolve_path_mut(&mut self.root_slot, &mut self.movable_store, movable, &path);
            slot.prune_unvisited_children(&mut orphaned, Some((&mut target, &mut undo_log)));
            slot.sweep_unused(pass, &mut orphaned, Some((&mut target, &mut undo_log)));
            self.path = path;
            self.undo_log = undo_log;
        } else {
            let slot = self.current_slot();
            slot.prune_unvisited_children(&mut orphaned, None);
            slot.sweep_unused(pass, &mut orphaned, None);
        }
        self.push_forgets(orphaned);
    }

    /// Accept cleanup callbacks whose slots just went away. They run at the commit drain, together
    /// with the `DisposableEffect` cleanups, so every forgotten callback runs before any remembered
    /// one.
    pub(super) fn push_forgets(&mut self, forgets: Vec<Box<dyn FnOnce() + Send>>) {
        self.deferred_forgets.extend(forgets);
    }

    /// Take everything queued for the commit drain.
    pub(super) fn take_forgets(&mut self) -> Vec<Box<dyn FnOnce() + Send>> {
        std::mem::take(&mut self.deferred_forgets)
    }

    pub(super) fn reset(&mut self) {
        self.path.clear();
        self.child_counters = vec![0];
        self.active_slot_key = 0;
        // Clear visited every frame — materialization collects only slots active this frame (fallback leftovers are not collected)
        // Also clear unconsumed descs (frame products left over from a panic) so that next frame, when a Clean slot is reused,
        // collect_desc_tree does not mistakenly collect an old desc and materialize the wrong node.
        // Descs of normal successful frames were already taken by collect_desc_tree (=None), so this has no effect.
        fn clear_visited(slot: &mut Slot) {
            slot.visited = false;
            let _ = slot.desc.take(); // discard the desc left over from a panicked frame
            for child in &mut slot.children {
                clear_visited(child);
            }
        }
        clear_visited(&mut self.root_slot);
        // The store is not part of the tree, so it needs the same per-frame clearing by hand: an
        // unvisited/leftover desc there must not be materialized on the strength of a stale frame.
        for store in self.movable_store.values_mut() {
            clear_visited(store);
        }
    }

    pub(super) fn truncate(&mut self) {
        let pass = self.frame_no;
        let mut orphaned = Vec::new();
        if self.tx_active {
            if let Some(&idx) = self.child_counters.first() {
                let slots: Vec<Slot> = self
                    .root_slot
                    .children
                    .drain(idx.min(self.root_slot.children.len())..)
                    .collect();
                if !slots.is_empty() {
                    self.undo_log.push(SlotUndo::TruncatedChildren {
                        parent: SlotTarget::Root(Vec::new()),
                        slots,
                    });
                }
            }
            let mut target = LazySlotTarget::new(None, &[]);
            self.root_slot.sweep_unused(pass, &mut orphaned, Some((&mut target, &mut self.undo_log)));
        } else {
            if let Some(&idx) = self.child_counters.first() {
                orphaned = SlotTable::truncate_children(&mut self.root_slot.children, idx);
            }
            self.root_slot.sweep_unused(pass, &mut orphaned, None);
        }
        self.push_forgets(orphaned);
    }

    pub(super) fn dispose_unplaced_movable(&mut self) {
        fn clear_references(
            slot: &mut Slot,
            path: &mut Vec<usize>,
            mut undo: Option<&mut Vec<SlotUndo>>,
        ) {
            if let Some(prev) = slot.movable_ref.take() {
                if let Some(log) = undo.as_deref_mut() {
                    log.push(SlotUndo::ClearedMovableRef {
                        target: SlotTarget::Root(path.clone()),
                        prev,
                    });
                }
            }
            for (i, child) in slot.children.iter_mut().enumerate() {
                path.push(i);
                clear_references(child, path, undo.as_deref_mut());
                path.pop();
            }
        }
        fn references(
            slot: &mut Slot,
            in_skip: bool,
            live: &mut crate::layout::node::SlotKeySet,
            path: &mut Vec<usize>,
            mut undo: Option<&mut Vec<SlotUndo>>,
        ) {
            if !slot.visited && !in_skip {
                // Scope residue can survive in the owning tree. Once omitted from an entered branch,
                // its references must never revive when that branch skips in a later composition.
                clear_references(slot, path, undo);
                return;
            }
            if let Some(id) = slot.movable_ref {
                assert!(
                    live.insert(id),
                    "multiple live placements of one movable handle are not supported; use distinct handles"
                );
                return;
            }
            let child_skip =
                in_skip || (slot.desc.is_none() && !slot.is_scope && slot.skip_modifier.is_some());
            for (i, child) in slot.children.iter_mut().enumerate() {
                path.push(i);
                references(child, child_skip, live, path, undo.as_deref_mut());
                path.pop();
            }
        }
        let mut live = crate::layout::node::SlotKeySet::default();
        let mut path = Vec::new();
        let mut undo_opt = self.tx_active.then(|| std::mem::take(&mut self.undo_log));
        for (i, child) in self.root_slot.children.iter_mut().enumerate() {
            path.push(i);
            references(child, false, &mut live, &mut path, undo_opt.as_mut());
            path.pop();
        }
        if let Some(log) = undo_opt {
            self.undo_log = log;
        }
        // A movable store that is going away can carry lifecycle callbacks (an effect placed inside
        // movable content). Its slots are dropped here, not truncated out of a parent, so collect
        // them explicitly — otherwise that cleanup would silently never run.
        if self.tx_active {
            let dead_ids: Vec<u64> = self
                .movable_store
                .keys()
                .copied()
                .filter(|id| !live.contains(id))
                .collect();
            for id in dead_ids {
                if let Some(slot) = self.movable_store.remove(&id) {
                    self.undo_log.push(SlotUndo::MovableStoreRemoved { id, slot });
                }
            }
            let dead_frames: Vec<u64> = self
                .movable_frame
                .keys()
                .copied()
                .filter(|id| !live.contains(id))
                .collect();
            for id in dead_frames {
                if let Some(prev) = self.movable_frame.remove(&id) {
                    self.undo_log.push(SlotUndo::MovableFramePrev { id, prev: Some(prev) });
                }
            }
            return;
        }
        let mut orphaned = Vec::new();
        for (id, store) in self.movable_store.iter_mut() {
            if !live.contains(id) {
                SlotTable::collect_forgets(std::mem::replace(store, Slot::new(0)), &mut orphaned);
            }
        }
        self.push_forgets(orphaned);
        self.movable_store.retain(|id, _| live.contains(id));
        self.movable_frame.retain(|id, _| live.contains(id));
    }

    /// Mark a slot key dirty from outside (triggered by a State change).
    /// Also recursively marks all ancestor slots, ensuring the parent start_restartable_group returns Enter.
    pub(crate) fn mark_dirty(&mut self, key: u64) {
        self.dirty_keys.insert(key);
        SlotTable::mark_dirty_path_scope(&mut self.root_slot, key);
        // Stored readers are not descendants of their host in the ownership tree. Route their
        // invalidation through each live reference so an otherwise clean host enters the placement.
        let mut invalidated = Vec::new();
        for (&id, store) in &mut self.movable_store {
            if SlotTable::mark_dirty_path_scope(store, key) {
                invalidated.push(id);
            }
        }
        for id in invalidated {
            SlotTable::mark_reference_path(&mut self.root_slot, id);
        }
    }

    pub(super) fn mark_reference_path(slot: &mut Slot, id: u64) -> bool {
        let mut found = slot.movable_ref == Some(id);
        for child in &mut slot.children {
            found |= SlotTable::mark_reference_path(child, id);
        }
        if found {
            slot.dirty = true;
        }
        found
    }

    /// Find the slot holding `key`: mark it and all its ancestors dirty. Ancestors are marked so the
    /// walk can REACH the reader (a clean group's body does not run, and its children are never
    /// visited) — Compose instead schedules the invalidated scope directly, without re-running the
    /// groups above it.
    ///
    /// A read that lands on a SCOPE (the common `let v = state.get(); Child { … v … }` shape inside a
    /// `#[composable]` body) marks that scope and its DIRECT children. The body itself always runs, so
    /// its children are what decide Skip/Enter — and winia cannot compare a captured value as a
    /// parameter the way Compose compares a lambda, so without this the child would keep rendering the
    /// value it captured last time. Deeper descendants still skip unless their own dependencies fired:
    /// this is a one-level approximation of Compose's "invalidate the reading scope", not the
    /// previously unbounded subtree re-entry, and a component that needs the whole subtree says so
    /// explicitly with `ctx.mark_subtree_dirty()`.
    pub(super) fn mark_dirty_path_scope(slot: &mut Slot, key: u64) -> bool {
        if slot.key == key {
            slot.dirty = true;
            if slot.is_scope {
                for child in &mut slot.children {
                    child.dirty = true;
                }
            }
            return true;
        }
        for child in &mut slot.children {
            if SlotTable::mark_dirty_path_scope(child, key) {
                slot.dirty = true;
                return true;
            }
        }
        false
    }

    /// Mark a slot and all its descendants dirty (scope invalidation propagation)
    pub(super) fn mark_dirty_subtree(slot: &mut Slot) {
        slot.dirty = true;
        for child in &mut slot.children {
            SlotTable::mark_dirty_subtree(child);
        }
    }

    /// Begin a composition scope (a scope node without a LayoutNode — dependency registration target + invalidation propagation unit)
    pub(super) fn start_scope(&mut self, key: u64) -> SlotStatus {
        let status = self.start_slot(key);
        // Mark the current (just-entered) slot as a scope
        if !self.current_slot().is_scope {
            if self.tx_active {
                self.record_current_meta();
            }
            self.current_slot().is_scope = true;
        }
        status
    }

    /// Start composing movable content #id at the current position.
    ///
    /// A `movable_ref` slot goes into the tree here. It holds nothing of its own — the descriptor walk
    /// inlines the store's subtree in its place — and composition then switches INTO the store, so the
    /// content's `remember`ed values live somewhere no branch can drop them.
    ///
    /// Pair with [`SlotTable::end_movable`].
    pub(super) fn validate_movable(&self, id: u64) {
        assert!(
            self.movable_composing.is_none(),
            "nested movable placement is not supported"
        );
        assert!(
            self.movable_frame.get(&id) != Some(&self.frame_no),
            "multiple placements of one movable handle are not supported; use distinct handles"
        );
    }

    pub(super) fn begin_movable(&mut self, key: u64, id: u64) {
        let prev_frame = self.movable_frame.insert(id, self.frame_no);
        if self.tx_active {
            self.undo_log.push(SlotUndo::MovableFramePrev { id, prev: prev_frame });
        }
        // The reference itself is an ordinary slot in the tree: the position it sits at is where the
        // content's nodes will be parented.
        let status = self.start_slot(key);
        if self.tx_active && (!self.current_slot().is_scope || self.current_slot().movable_ref != Some(id)) {
            self.record_current_meta();
        }
        self.current_slot().is_scope = true;
        self.current_slot().movable_ref = Some(id);
        let _ = status;

        // The reference slot is COMPLETE: it holds nothing of its own (the walk inlines the store in
        // its place), so close it before switching into the store. Leaving its path frame open put the
        // rest of the invoking component's composition INSIDE the ref slot — measured: the navigation
        // suite's item lost its label child, because everything composed after the payload landed
        // under a slot the walk ignores (`navigation_bar.rs:659`, `navigation_rail.rs:1396`,
        // "index out of bounds: the len is 2 but the index is 2").
        self.end_slot();

        if let Some(store) = self.movable_store.get_mut(&id) {
            // Calling the retained lambda can supply fresh captured values even without a move.
            // Until lambda/parameter revisions are modeled explicitly, re-enter its readers rather
            // than skipping clean wrappers around the latest payload. Remembered values stay intact.
            SlotTable::mark_dirty_subtree(store);
        }
        let store_existed = self.movable_store.contains_key(&id);
        let store = self.movable_store.entry(id).or_insert_with(|| {
            let mut store = Slot::new(mix_key(0x6d6f_7661_626c_6501, id));
            store.is_scope = true;
            store.movable_store = Some(id);
            store
        });
        store.visited = true;
        if self.tx_active && !store_existed {
            self.undo_log.push(SlotUndo::MovableStoreInserted { id });
        }
        // Save the invoking site's position and hand composition over to the store. The order matters:
        // the save must happen AFTER the ref slot is closed, or the saved path carries the ref's own
        // frame and every later invocation lands one level too deep.
        self.movable_saved_path = std::mem::take(&mut self.path);
        self.movable_saved_counters = std::mem::take(&mut self.child_counters);
        self.child_counters.push(0);
        self.movable_composing = Some(id);
    }

    /// Stop composing movable content, back at the position that invoked it.
    pub(super) fn end_movable(&mut self) {
        assert!(
            self.path.is_empty(),
            "unbalanced nodes inside movable content"
        );
        let count = self.child_counters.first().copied().unwrap_or(0);
        let pass = self.frame_no;
        // This root is not closed by end_restartable_group. Trim its uncomposed tail here, otherwise
        // descriptor replay resurrects removed conditional/list children.
        let mut orphaned = {
            if self.tx_active {
                let path = std::mem::take(&mut self.path);
                let movable = self.movable_composing;
                let mut target = LazySlotTarget::new(movable, &path);
                let mut undo_log = std::mem::take(&mut self.undo_log);
                let slot = resolve_path_mut(&mut self.root_slot, &mut self.movable_store, movable, &path);
                let mut out = Vec::new();
                let slots: Vec<Slot> = slot.children.drain(count.min(slot.children.len())..).collect();
                if !slots.is_empty() {
                    undo_log.push(SlotUndo::TruncatedChildren {
                        parent: target.get(),
                        slots,
                    });
                }
                slot.sweep_unused(pass, &mut out, Some((&mut target, &mut undo_log)));
                self.path = path;
                self.undo_log = undo_log;
                out
            } else {
                let slot = self.current_slot();
                let mut out = SlotTable::truncate_children(&mut slot.children, count);
                slot.sweep_unused(pass, &mut out, None);
                out
            }
        };
        self.push_forgets(orphaned);
        self.movable_composing = None;
        self.path = std::mem::take(&mut self.movable_saved_path);
        self.child_counters = std::mem::take(&mut self.movable_saved_counters);
    }

    pub(super) fn abort_movable(&mut self) {
        let id = self
            .movable_composing
            .take()
            .expect("a movable placement is active");
        let removed_store = self.movable_store.remove(&id);
        let removed_frame = self.movable_frame.remove(&id);
        if self.tx_active {
            if let Some(slot) = removed_store {
                self.undo_log.push(SlotUndo::MovableStoreRemoved { id, slot });
            }
            if let Some(prev) = removed_frame {
                self.undo_log.push(SlotUndo::MovableFramePrev { id, prev: Some(prev) });
            }
        }
        fn clear_reference(
            slot: &mut Slot,
            id: u64,
            path: &mut Vec<usize>,
            mut undo: Option<&mut Vec<SlotUndo>>,
        ) {
            if slot.movable_ref == Some(id) {
                slot.movable_ref = None;
                if let Some(log) = undo.as_deref_mut() {
                    log.push(SlotUndo::ClearedMovableRef {
                        target: SlotTarget::Root(path.clone()),
                        prev: id,
                    });
                }
            }
            for (i, child) in slot.children.iter_mut().enumerate() {
                path.push(i);
                clear_reference(child, id, path, undo.as_deref_mut());
                path.pop();
            }
        }
        let mut path = Vec::new();
        let mut undo_opt = self.tx_active.then(|| std::mem::take(&mut self.undo_log));
        clear_reference(&mut self.root_slot, id, &mut path, undo_opt.as_mut());
        if let Some(log) = undo_opt {
            self.undo_log = log;
        }
        self.path = std::mem::take(&mut self.movable_saved_path);
        self.child_counters = std::mem::take(&mut self.movable_saved_counters);
    }

    /// Ends the composition scope
    pub(super) fn end_scope(&mut self) {
        // Compiler-only scopes always execute their bodies when reached, so unvisited children
        // and unused remembered values/effects are absent and must be disposed with their forgets.
        self.finish_entered_slot();
        self.end_slot();
    }

    /// Sets whether the current (top-of-stack) slot is a scope (reset to a plain node when start_node reuses a scope slot)
    pub(super) fn set_current_scope(&mut self, is_scope: bool) {
        if self.current_slot().is_scope != is_scope {
            if self.tx_active {
                self.record_current_meta();
            }
            self.current_slot().is_scope = is_scope;
        }
    }

    fn record_current_meta(&mut self) {
        let target = self.current_target();
        let slot = self.current_slot();
        let meta = SlotUndo::SlotMeta {
            target,
            key: slot.key,
            dirty: slot.dirty,
            visited: slot.visited,
            is_scope: slot.is_scope,
            movable_ref: slot.movable_ref,
        };
        self.undo_log.push(meta);
    }

    /// Finds the node for `key` in the slot tree and marks it and all its ancestors dirty.
    /// Returns true when the target was found.
    /// Returns the slot's path in the tree (used for measured_size lookup when reusing LayoutNodes)
    pub(super) fn current_path(&self) -> &[usize] {
        &self.path
    }

    /// An upper bound on how many layout nodes this composition can materialize: every slot in the
    /// tree, plus the root. Used by `materialize` to size the arena ONCE instead of letting it grow,
    /// and by `collect_live_keys` for the live-key set.
    ///
    /// Computed by SUMMING the root's children's subtree counts, not by reading the root's own
    /// `children_count`: that field is written by `end_slot`, and the root slot is never ended, so it
    /// holds its constructor value (1) forever. A first version of this read it directly and every
    /// "reserve" built on it asked for 2 nodes — which is how a reserve can look like a win (the
    /// hasher it shipped with was doing the work) and still be a no-op (`docs/benchmarks.md`).
    ///
    /// The bound over-counts (scope slots materialize nothing, and a claimed subtree allocates
    /// nothing), which is the safe direction: capacity that goes unused costs address space, not work,
    /// and a reserve against capacity already sufficient is a comparison.
    pub(crate) fn slot_count_bound(&self) -> usize {
        1 + self
            .root_slot
            .children
            .iter()
            .map(|child| child.children_count)
            .sum::<usize>()
    }

    /// Collect slot keys that remain part of the current composition. A skipped
    /// subtree is retained structurally even though its descendants were not visited.
    ///
    /// The set is RESERVED from the slot tree's own node count (`children_count`, maintained by
    /// `end_slot`) rather than growing: a `HashSet` filling up to 4000 entries rehashes everything
    /// several times on the way, and this runs every frame. `SlotKeySet` carries the cheap hasher for
    /// the same reason — both together were worth 2x on this call (`docs/benchmarks.md`).
    ///
    /// Returns how many slots it SKIPPED: slots that are still in the tree but were not composed this
    /// frame and are not inside a skipped subtree. The count is free here (the walk is already
    /// descending past exactly those slots) and it is the evidence for a claim that matters when
    /// somebody wants to replace this set with "every slot in the tree" — see the test that reads it.
    /// Note it only means anything at THIS moment: materialize later consumes the frame's markers
    /// (`desc` and `skip_modifier` are `take()`n), so the same tree read after a frame looks like it
    /// has far more residue than it did during composition.
    pub(super) fn collect_live_keys(&self, out: &mut crate::layout::node::SlotKeySet) -> usize {
        fn visit(
            slot: &Slot,
            out: &mut crate::layout::node::SlotKeySet,
            in_skip: bool,
            skipped: &mut usize,
            stores: &HashMap<u64, Slot>,
        ) {
            if !slot.visited && !in_skip {
                *skipped += 1;
                return;
            }
            out.insert(slot.key);
            if let Some(id) = slot.movable_ref {
                if let Some(store) = stores.get(&id) {
                    let replay = !store.visited;
                    out.insert(store.key);
                    for child in &store.children {
                        visit(child, out, replay, skipped, stores);
                    }
                }
                return;
            }
            let child_in_skip =
                in_skip || (slot.desc.is_none() && !slot.is_scope && slot.skip_modifier.is_some());
            for child in &slot.children {
                visit(child, out, child_in_skip, skipped, stores);
            }
        }

        // An upper bound: every slot in the tree, whether or not it turns out to be live.
        out.reserve(self.slot_count_bound());

        let mut skipped = 0usize;
        for child in &self.root_slot.children {
            visit(child, out, false, &mut skipped, &self.movable_store);
        }
        skipped
    }
}
