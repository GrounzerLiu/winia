# Winia retained runtime: design and migration specification

**Status: staged implementation against `v2@2c33e9d`.** See the [delivery plan](retained-runtime-plan.md) for the
delivery sequence and [the benchmark notes](benchmarks.md) for the numbers behind each claim.

Implemented: one snapshot walk in layout preparation, with the forward read map kept as pre-images
instead of being deep-cloned (the first of the section 7 categories to lose its up-front copy;
four now use first-write pre-images); allocation
identity validation on subcomposition and ordinary node reuse; stable leaf groups that retain their
links and update plain labels individually; independent restart for plain labels that own their reads
(section 3.3); origin-only layout reuse (section 4.0); a subscription prune that runs only when the
dependency graph moved, and a prune and dirty-key walk on the pre-mixed hasher the key maps use.
An all-skipped tree keeps its reuse index across composes without a layout in between: one descriptor
claims the existing root and the distinct claimed count equals the index size, so the map is moved out of
the removal path and republished after the commit without a refill walk (`a_claimed_root_keeps_its_index_between_layouts`).
A per-composer request epoch is bumped by every enqueue. A compose pass snapshots it before draining,
and records it as acknowledged only when the pass commits, so a write that lands during the pass leaves
a newer request outstanding.
The section 2 lifetime table is mapped to named tests (and its remaining assertion gaps) in
[the lifetime audit](retained-runtime-lifetime.md).
The window composition convergence loop spends at most sixteen passes per frame; when the budget is
spent the remaining requests stay queued for the next frame instead of spinning this one.
Placement reads go to their own map (`place_slot_reads`) and every `place` call runs inside
`DepMode::Place`; a state read only by placement classifies as place-dirty. When the node is clean
and its constraints match, `measure_node` replays `place` from the cached placement recipe without
measuring, and the policy's measurement reads stay as they were (section 6 first cut).
Section 7's geometry category records first-write pre-images: `geometry_journal` keeps a
stamped frame per layout transaction (a nested subcomposition layout pushes its own frame), and the
measure engine, policy boundaries, placement-only replay, root size write, subcomposition adoption
and `free_node` call `record_geometry_preimage` before they change geometry. A node is recorded at
most once per pass and folded nodes are never recorded. Production rollback restores geometry from
these journal entries alone; `LayoutTransaction::new` no longer captures one geometry state per arena
slot. The old pass-start capture survives only behind the `geometry_snapshot_oracle` oracle switch
(tests and the bench comparison arm), where rollback compares every journal entry with it and
restores from it.
The scroll-limit category shares that frame: `record_scroll_limit_preimage` stores a `fling_limit`
state's old value on its first write in the pass (the measure engine for plain scroll containers,
and the lazy list and staggered-grid policies). Production rollback restores these limits through
the raw backchannel writer, so undoing a failed pass does not notify readers, and the pass-start
whole-tree scan for scroll states now runs only in the oracle arm.
Built-in policy placement writes (child position plus measured size) go through the single entry
`layout::node::apply_placement`; the measure engine still records the children's geometry
pre-images before calling any policy, so custom policies that assign the fields directly remain
covered.
Flex measurement counts weighted children during its first pass and, when there are none, skips its
`allocated_main` allocation, the second measurement pass and the weighted-space sum.
The allocation category records every arena free-list mutation (`record_node_freed`,
`record_node_allocated`, and the policy pairs) as an `AllocationOp` in the transaction journal;
rollback replays the inverse of each op in reverse, so a slot allocated and freed again within one
pass ends where it started. `LayoutTransaction::new` no longer clones the two free lists; the
pass-start copies remain only in the oracle arm, where rollback asserts the journal reproduced them.
The child-link category records a parent's `children`, `subcomposed_child` and `subcomposed` flag
before a pass re-parents it (`adopt_parked` records it before the adoption sets the flag).
The dependency-publication category has its first piece: the reverse layout table (`layout_deps`)
is copied only when the pass actually rebuilds it, through `LayoutTransaction::capture_layout_deps`,
instead of at transaction start. A pass that leaves the read graph alone keeps the snapshot empty
and rollback leaves the table alone; `bench_clone_layout_deps` keeps the old up-front clone as a
same-binary benchmark arm. The handle maps (`layout_signal_handles`, `slot_deps`) and the compose
snapshot still copy eagerly; a journal for the layout handle map was measured and reverted because
the up-front `Arc` map copy was cheaper than the per-frame membership checks the journal needed.
Reader kinds now use the phase vocabulary in code as well: `DepMode` names `Compose`, `Measure` and
`Place`. The draw path takes no reader frame of its own: paint reads committed geometry and
`Visual` channels through `peek`, and a `Visual` write requests a paint (section 3.2).

Section 3.2's revision recheck now covers the one path that publishes user output without a compose
pass: an independent label restart. `note_observed_revision` keeps the `(signal, revision)` pair of
every tracked read in the frame, and `checkpoint_dependency_revisions` rejects the pass before any
node is patched when a read no longer sees the revision it observed. The write that crossed the
read has already queued its state, and the uncommitted `PendingBatchGuard` restores the batch, so
the retry reads the new value. Compose passes keep the older, sufficient handshake:
`enqueue_if_changed` queues the state after the read, so the next pass reruns the reader.

The draw side needs no read frame of its own in this codebase. Paint reads committed geometry and
`Visual` channels through `peek`, which never registers a dependency; `Visual::set` bumps the visual
epoch and calls `request_paint_redraw` instead of queueing composition. So the caret-style write the
design uses as its example already costs one paint and no compose or measure. The placement reader
is the separate frame that exists (`DepMode::Place`), and the three live phases are named
`Compose`, `Measure` and `Place`.

Section 5's "if geometry is inconsistent: do not present a partial tree" is enforced at the commit
boundary rather than by a per-frame validation walk. Layout is transactional: a panic rolls the
pass back, and the rollback now also clears `layout_valid`, so the frame-level `catch_unwind` skips
the picture and the next frame measures again instead of early-returning onto geometry the failed
pass never committed. `a_failed_layout_keeps_the_next_frame_from_early_returning` proves both
halves: the flag is false after the panic, and the retry reports a fresh measurement even with the
same constraints the failed pass was given. A replaced
parked subtree is no longer freed in the middle of the pass: `adopt_one` defers it through
`defer_node_free`, so the node and its content stay valid for a rollback to re-link. Rollback
re-applies each link pre-image in reverse; commit frees the deferred nodes once the pass is durable
(the same frame, just after the commit point).
The first section 10 gate is in place: `runtime::composer::replay_tests` drives two independent
composers, each with its own state handles, through one scripted sequence (initial layout, keyed
move plus insert, a shared size change, a second move under different bounds, a removal) and
compares a normalized tree after every step. Arena indices are replaced by preorder ordinals;
slot key, parent ordinal, position and size bits, child order and the subcomposed flag must match.
Pending-id count, reuse-index size and arena size are compared as counts because state ids are
process-global. The gate also compares the side-effect log after every step and, in section 10,
runs the same script in two independent child processes; literal paint commands stay with
`render_snapshot` and `visual_matrix`, and the fixture carries no wall clock.
The section 2/7 invariant helper now also checks the arena against the allocator and the reuse index:
a free slot is listed once and is unreachable from the root, and `prev_node_by_key` has exactly one
entry per reachable node that resolves back to that node.
`arena_invariants_survive_a_replaced_subcomposition` runs those checks across two subcomposition
adoptions: the first adopted subtree is deferred, freed at commit and replaced by the second, and the
old slot is on the free list exactly once and no longer reachable.

Open: the rest of the dependency-publication journal (section 7: `layout_signal_handles`,
`slot_deps` and the compose snapshot still copy eagerly) and cached drawing (section 8). Owner
ordering, the independent-process replay and the layout-direction record are implemented; the
ordered change list, scope records/output anchors, container-body restart, draw reader frame and
policy-version/clip/transform records were closed as not applicable (sections 3.2, 6.1 and 10).

**Identity boundary.** `NodeHandle` pairs an arena index with `LayoutNode.id`. The host owns its subcomposition cache, parking queue and ordinary reuse index. A new occupant of a recycled slot receives a different ID. Subcomposition checks the allocation at adoption. Ordinary reuse also checks the logical slot key before modifier comparison, materialization, shared-source detachment or reclamation. Handles are local to one composer.

## 1. Decision and scope

Keep one arena of layout nodes and one slot table for composition. Change how the runtime finds and updates their contents. After initial composition, a state write should identify its readers, and a reader should have direct access to the output it owns. Do not start at the window root merely to find that output.

A useful counterexample is a list with 1,000 stable rows. If only the label of row 17 changes, the intended steady state is one independently restartable reader, one text patch, and only the measurements required by that patch. If the new label wraps, later rows may need placement. If a parent reads all labels to sort the list, that parent must run. The design promises locality of independent work, not constant frame time.

### Current boundaries and replacements

| Baseline entry point | Current responsibility that must survive | Target owner |
| --- | --- | --- |
| [State](../winia/src/runtime/state.rs) | Track reads, notify subscriptions and wake the event loop | A per-composer observer index, with phase and revision |
| [Slot table](../winia/src/runtime/composer/slot_table.rs) | Remembered state, group identity, skip and disposal | Stable scope records and ordered output anchors |
| [Composer](../winia/src/runtime/composer/engine.rs) | Resolve pending reads, compose, reconcile and lay out | Schedule affected owners, commit changes, route downstream work |
| [Materialization](../winia/src/runtime/materialize.rs) | Apply node descriptors, claim skipped output, repair links and catch duplicate keys | Validate and apply a bounded edit list; retain the existing path during migration |
| [Transactions](../winia/src/runtime/composer/transactions.rs) | Restore layout and dependency state after a panic | Per-pass snapshots first, then a first-write journal |
| [Measurement](../winia/src/layout/node/measure/engine.rs) | Apply dirty paths, measure and place | Two observer phases sharing geometry and constraints |
| [Window](../winia/src/app/per_window/core.rs) and [paint](../winia/src/render/pass.rs) | Stabilize updates, cull, draw in order and present | A window scheduler and optional, bounded layer reuse |

Do not copy the complete stored-chain requirement from `exp/scoped-reentry`. It couples a leaf optimization to the ownership of every ancestor closure. Do not delete the reuse index before independent ownership is valid: the same-frame second compose can otherwise erase skipped children. The [frame measurements](frame-pipeline.md) also rule out making recorded pictures the universal cache.

## 2. Ownership and identity

```text
Window W                       frame requests, surface generation, layer budget
  Composer C                   inbox, scope storage, node arena, observer index
    Scope P                    remembered state, child slots, output anchors
      Scope R (row 17)         restart inputs, read set, anchors in parent N
        leaf output T  ------> Node T (text, geometry, paint data)
  Overlay composer O           separate identity space, same presentation target
```

A scope is an execution and lifetime boundary. A node is a layout and drawing object. A scope may emit no nodes, multiple siblings or a nested subtree. A draw boundary need not be a composition boundary. Do not merge these three concepts.

```rust
// Proposed internal records, not public Rust signatures.
struct Handle { owner: ComposerId, index: usize, generation: u64 }
struct ScopeId(Handle);
struct NodeId(Handle);
struct OutputRange { parent: NodeId, begin: Anchor, end: Anchor }
struct ScopeRecord {
    parent: Option<ScopeId>,
    restart_owner: ScopeId,
    restart: Option<OwnedBody>,
    context: EntryContext,
    outputs: Vec<OutputRange>,
    last_run: Epoch,
}
enum Reader { Compose(ScopeId), Measure(NodeId), Place(NodeId), Draw(NodeId), Layer(LayerId) }
```

**Not built in this runtime.** `ScopeRecord`, `OutputRange` and a per-scope `OwnedBody` describe a
retained output stream. Here the arena tree is the output: materialize rebuilds a parent's child
vector with keyed reuse and patches leaves in place. Section 10 records the disposition and the
conditions to reopen.

- Keep raw arena indices inside a validated, synchronous borrow. Store typed handles in queues and cross-pass records. A handle resolves only if its owner, occupied slot and generation match. Increment the generation before recycling; retire a slot on overflow. Never reuse composer identities while messages can still target them.
- A composition key identifies a logical child within its parent and call site. It is not a physical address. Preserve existing `ctx.key` and `remember_at_key` behavior. Detect duplicate identities before publication, with the owning scope and call site in the diagnostic.
- Store output anchors in the ordered child sequence, not as absolute offsets in every sibling. A pair of adjacent anchors represents an empty group and permits insertion without rediscovering the parent. Nodes below an emitted layout parent belong to that parent; a scope does not copy its descendants into every ancestor record.
- Reuse the existing child vector for traversal. A structural splice can move a suffix; repair affected positions only in that parent. Do not claim constant-time insertion. A property patch must not consult sibling positions.
- Maintain a forward mapping from a live slot to its output and a reverse owner on each node. Debug checks reconstruct ownership from the roots and compare both directions. A live node has exactly one structural parent or is an explicit root. A transition ghost is an additional root, not an orphan to sweep.

### Lifetime protocol

| Event | Identity and effects | Queued work |
| --- | --- | --- |
| Skip | Keep outputs, state, reads and callbacks | Preserve independently dirty descendants |
| Keyed move under the same owner | Keep matching records; reorder output without disposal | Revalidate parent constraints and placement |
| Ordinary removal | Detach, invalidate handles, unsubscribe, cancel input and focus references, then run disposal once after commit | Drop messages for retired generations |
| Explicit movable content | Transfer ownership as a unit; refresh inherited context | Rebind subscriptions before retiring old routing |
| Shared transition exit | Transfer paint ownership to the transition root; exclude it from normal hit testing | Keep paint resources until the flight ends, then release once |
| Parked subcomposition | Keep its own identity domain until adoption commits | Never interpret a child arena index as a parent index |

## 3. Restart and dependency protocol

The reader is determined by the phase in which `get()` executes. `peek()` remains untracked. The same signal can invalidate multiple readers. Keep `Backchannel` for deliberate write-back without notification. Preserve `Visual` and `Animating` behavior while migrating call sites; scheduling a wake and recording a dependency are different decisions.

### 3.1 Safe entry under Rust borrowing rules

1. Start with restartable bodies that own their inputs. A valid entry contains the current input handles, group identity, statement/key context, output cursor, and references to the active local providers. Replace the entry on each successful parent update, even when output compares equal but a callback has changed.
2. A borrowed `FnOnce`, a method borrowing `self`, or a value-returning body that must deliver a result to its caller stays inline. Register composition reads against its nearest executable owner. Never extend a borrow to a frame lifetime. A window root is the final fallback and must resolve the latest published content.
3. Before invoking the entry, resolve its generation and provider chain. If the owner moved or a provider changed, refresh the context or schedule the enclosing owner. Restore key and local stacks with a guard on both success and unwind. A plain container between the reader and the root is not itself a reason to restart the root.
4. Preserve the current `ctx.changed` contract. Never skip an incoming parameter or closure just because no equality comparison was generated. When comparison is unavailable, enter conservatively. The macro must not add a blanket `Clone + static` requirement to existing call sites.

### 3.2 Publishing reads without losing writes

Keep both `signal -> readers` and `reader -> (signal, observed revision)` within the composer. A writer only enqueues the signal and newest revision into subscribed inboxes; it never dereferences nodes or invokes UI closures. Take a snapshot of a batch before executing it. New writes go into the next batch.

```text
observe(reader, body):
    start a nested read frame; retain the previous committed edges
    subscribe before sampling each new signal; read a consistent value and revision
    run body, staging edits and distinct observed revisions
    on success: publish edits and replace edges for this reader only
    recheck revisions; enqueue a retry if a signal changed during the read
    on failure: discard staged edits and provisional edges, merge pending revisions
```

Use the existing signal synchronization for the value/revision sample; retry if a read spans a write. Do not overwrite an earlier revision with a later read of the same signal and silently accept a torn result. A skipped reader does not publish an empty read set. Remove a queue subscription only when its last observer in that composer disappears. Track derived-state dependencies separately so equivalent derived values need not invalidate consumers.

### 3.3 First implemented slice

`ctx.independent_label(read)` stages a reader during composition. `Text::new(read())` still runs in that pass, and the reader is published with the string it produced and the scope that owns its reads. A successful pass preserves registrations in live, skipped scopes and replaces registrations in entered scopes; removed scopes are dropped. A failed pass discards its staged readers.

`recompose` tries the pending batch against that set before entering the root composition. Each state in the drained composition batch must have only registered label readers and no layout readers. The check uses the drained batch so it also covers a mixed notification arriving after the earlier layout classification. Root invalidations, stale node bindings, or non-plain text modifiers also fall back: the batch is restored and ordinary composition handles it.

The fast path runs all readers inside a dependency frame keyed to each scope before applying any text edits. If a reader panics, no text from the batch is published and the notifications remain retryable. On success, changed text refreshes the node snapshot and invalidates layout; new reads replace each label scope's previous edges.

The entry an owner publishes is therefore narrower than section 3.1 describes: the reader owns its state handles, and key and local context come from the scope it was staged under rather than being rebuilt. Containers, multi-node bodies and readers that depend on composition locals do not qualify yet.



### 3.4 Lazy-list evidence and publication

`LazyList::build` calls item content while composing its entered item groups. Measurement-time
subcomposition is a separate path, with its own composer. The previous claim that lazy item content
is generally composed during measurement was incorrect.

The current implementation publishes registrations after composition and can also merge labels staged
on the same composer during a successful layout. `independent_label_falls_back_inside_a_lazy_list`
observes a root pass after a lazy-item state change. After the first layout all seventeen composed
row states have only independent-label readers (probe: 17 states, 17 readers inside the label set, 0
outside) and the changed row state is not in `layout_deps` (asserted in the test). The fallback is
instead caused by the list's own measurement bookkeeping: after that layout the pending queue already
holds four state ids, one of them `known_total` (asserted), each with a compose reader that is not an
independent label (probe). The row write joins that batch, so `try_restart_independent_labels` refuses
at the reader check. After the fallback pass a second row write still took the root path, and the
pending queue held two ids after that write.

With the frame loop left to converge, the list does reach the fast path. Three more
recompose+layout passes after the first layout settle the pending queue (4 → 1 → 1 → 0). The next
row write is then served by `try_restart_independent_labels`: the build closure does not run (root
counter stays 0), exactly one label reader runs, and the queue stays empty. Both phases are asserted
in the same test. The early root passes are therefore the cost of settling the list's bookkeeping,
not a permanent property of a lazy list.

## 4. Incremental application of output

### 4.0 Origin-only layout reuse

When only a composer window origin changes, the committed geometry remains valid. The composer reuses
the measured tree and runs the existing position callback traversal in window coordinates. The guard checks
constraints, layout validity, dirty keys, pending layout and composition notifications, removed slots, pending
publications and the root measurement cache before returning. The notification checks reuse one queue snapshot;
a pending notification for a subscribed bring-into-view requester also takes the ordinary layout path. The
guard does not scan nodes for requesters, but callback dispatch keeps its existing modifier scans and traversal.
A failed check uses the ordinary transactional layout path.

The composer stages an ordered change list against the last committed tree. Node creation and policy allocation remain in the arena. A batch must validate ownership, generations, anchor ranges and key uniqueness before making any visible edits.

**Not built in this runtime.** Structural change is applied by materialize's child-vector rebuild;
the ordered list below is the reopen condition in section 10, not an outstanding step.

```text
Insert(parent, before_anchor, new_output)
Patch(node, expected_kind, changed_fields)
Move(range, new_parent, before_anchor)
Remove(range)
```

For a keyed list `[A,B,C] -> [C,A,D]`, match by logical key within the list, detach B for deferred disposal, move C before A, insert D after A. A and C keep state and handles. Resolve each anchor against the staged order, not the original numeric offset. Reject cycles and moves into a removed parent. An ordinary key match across unrelated parents is not an implicit movable-content transfer.

### 4.1 First patchable case

`collect_leaf_slots` walks visited output through transparent scopes and borrows the slot payloads in order. It checks allocation identity, parent, position and leaf shape against the mounted children. `collect_leaf_updates` checks the final length before taking any child payload or consuming its reuse entry. A mismatch anywhere leaves the entire group available for structural collection. Missing index entries, nested layout nodes, movable references, skipped nodes, subcomposition and leaves painted outside the tree also use the structural path.

For a validated group, the collector marks plain labels reused and emits a `LeafUpdate::Label` only for a changed modifier, a pending invalidation or a changed selection color. A callback or other general leaf keeps a full `DescNode` and a `General` marker in the ordered update list. `patch_leaves` consumes those descriptors in marker order with `Attachment::Retain`. An empty update list preserves all child links. A missing list selects structural attachment. The parent still applies its own policy and modifiers, and pending measurement invalidations survive until layout.

Composition still builds each slot payload. Validation, comparison and temporary storage for borrowed slots scale with the number of siblings. The sparse list reduces the work passed to the materializer.

| Difference | Work to enqueue |
| --- | --- |
| Identical output and dependencies | None; still commit the read frame |
| Label text or font metrics | Invalidate paragraph and measurement; update semantics; redraw |
| Paint-only brush, validated not to affect measurement | Draw the containing boundary |
| Listener replacement | Publish the new callback; refresh input registration without resetting focus |
| Layout modifier, constraints or child membership | Invalidate the policy owner and dependent placement |
| Unknown descriptor field or incompatible content kind | Conservative materialization, including clearing stale IME and selection state |

A second compose before layout must see the last committed output. The current `prev_node_by_key` index can survive an entire skipped tree when one descriptor claims the existing root and the distinct verified node count equals the index size. Move that map out of the removal path while shared sources and removed nodes are processed. Republish it after the composition commits. This avoids both a second map and a refill walk.

Partial claims and structural edits still consume entries. A subsequent compose without layout refills from the live arena. Layout continues to rebuild the index while propagating dirty bits and restores the prior map on rollback. Keep these paths until incremental edits maintain complete ownership information.

## 5. Scheduling one window frame

A window owns one inbox per composer (including overlays) and one presentation request. Background writers enqueue revisions. The UI thread alone mutates the tree. Request a wake on the transition from no work to work unless an animation tick already guarantees a frame. After clearing the wake flag, check the inbox again so a racing write cannot be stranded.

```text
frame(window, external_redraw):
    advance animations once using one timestamp
    merge inboxes into deduplicated reader queues
    while there is work before draw and the pass budget permits:
        restart ready owners in parent-before-child order
        validate and commit output and composition reads
        measure invalid roots under current constraints
        place changed branches and publish geometry
        dispatch committed callbacks; merge newly arrived work
    if work remains: keep it queued and request another frame
    if geometry is inconsistent: do not present a partial tree
    if external_redraw or content_dirty or composite_dirty:
        paint in z order, compose overlays and submit once
    retain a redraw request on surface loss or failed submission
```

Use a monotonically increasing request epoch per composer, not a comparison between revision numbers of unrelated signals. A work item carries the latest requested epoch. A successful invocation acknowledges only work covered by its read snapshot. New writes survive even if they target a reader currently on the stack. Order pending owners by depth and stable sequence; revalidate depth after moves. No global depth walk is needed for a property change.

### Parent and child are both dirty

| Result of running the parent | Treatment of the queued child |
| --- | --- |
| Parent ran the child with current inputs | Consume only the epochs observed by that invocation |
| Parent skipped a still-live child | Keep the child in the queue and call its entry |
| Parent removed the child and reused its slot | Discard the old handle; the new generation has its own reads |
| Parent changed a local provider or moved the child | Resolve the new entry context before invoking it |
| Parent failed before commit | Discard provisional acknowledgements and restore both requests |

A phase may invalidate an earlier phase. Do not recurse into composition from a state setter, measure callback or paint callback. Use the existing window stabilization boundary for a bounded retry. On exhaustion, retain pending requests, log the repeatedly invalidated reader and state in diagnostics, and yield to the event loop. Never spin to convergence in a single callback.

## 6. Measurement, placement and geometry

Track two distinct read frames. The measure record implemented here is the incoming constraints, the
layout direction the measurement was produced under and the measured size; the placement record is
the placement recipe. Density is ambient (`with_density`), and a system font-scale change forces a
root recomposition rather than entering the cache key. The policy version, clip and transform are
deliberately not records: section 6.1 gives the measurement that rejected object identity, and
clip/transform are paint inputs. A cache hit keeps the old reads; it is not a measurement with an
empty read set.

| Cause | Earliest required phase | When propagation can stop |
| --- | --- | --- |
| Parent constraints or policy changed | Measure the affected policy owner | Descendant constraints, inputs and measurement reads are unchanged |
| Child text changed | Measure the leaf with valid constraints, or its policy owner if constraints are coupled | All outputs used by the parent are equal, including baselines and intrinsic values |
| Offset used only by placement | Place | Geometry and downstream coordinate dependencies are unchanged |
| Window origin moved | Publish new global positions | Local size may stay valid; anchored overlays and position callbacks still update |
| Scroll crosses a lazy viewport boundary | Update visible slots, then measure newly required items | Retained items still have valid constraints and content |
| Unknown custom measurement policy | Use the existing conservative ancestor path | Only after dependency use can be established |

For a weighted row, do not independently measure a child with stale constraints: restart the policy that distributes space. For subcomposition, create a nested read frame and stage adoption; publish child ownership only after the parent measurement succeeds. Coordinate consumers (hit testing, selection, IME, accessibility, overlays and position callbacks) must all see the same committed transform. A paint cache never substitutes for geometry.

### 6.1 First production change and its limit

The unchanged-frame guard stays ahead of `LayoutTransaction::new`. For a real layout the transaction reserves space for the node snapshot, visits each arena slot once, saves geometry and both scroll limits, then clears the old `layout_dirty` flag if a root exists. The composer drains layout-only notifications into the key set and propagates the current keys. The old flag is not a source of pending invalidations. A rootless pass retains its old flag behavior.

The measurement cache is keyed by the constraints AND the layout direction the measurement was
produced under (`cached_layout_direction`). Every fold check compares both, and the layout early
return refuses to reuse geometry when the root's cached direction is stale. A direction flip with
unchanged constraints therefore re-measures instead of folding the mirrored placements away; the
direction belongs to the measure record, not to composition-only invalidation. The policy version
is deliberately NOT part of the cache key: materialize allocates a fresh policy object even for an
unchanged descriptor, so object identity would force a measure on every frame (measured by two
tests before the attempt was reverted). A policy whose behaviour changed reaches layout through the
dirty descriptor or its layout reads; clip and transform are modifier state that paint reads and
are not layout records.

This is a reduction in preparation visits, not a sparse transaction. It still copies one record per arena slot. The dirty-path walk, measurement, post-order layout index, dependency reconciliation and drawing are outside this counter. The index walk also propagates dirty bits to parents. Keep it until another mechanism provides that guarantee.

## 7. Commit and recovery

Composition and layout are separate commit boundaries. A successful composition followed by a failed layout retries layout against the committed composition; it does not run already committed effects twice. No new frame is presented until the geometry for that composition is valid.

| Failure point | Restore or discard | Retry rule |
| --- | --- | --- |
| Body or output validation | Discard provisional entries, reads, anchors and edits; unwind local/key stacks | Retain old subscriptions and merge pending revisions |
| Partial application | Undo links, slot ownership, handle generations and callback replacements in reverse order | Retry from a consistent owner; never publish half a splice |
| Measure or placement panic | Restore node geometry, scroll limits, arena free lists, parked children, previous reuse index and layout subscriptions | Drop untrustworthy measurement caches and force a fresh measure |
| Effect after commit | Keep committed tree and mark the effect as already dispatched | Report the failure without replaying prior effects |
| GPU resource failure | Drop affected surfaces, retain CPU output and redraw requests | Repaint directly or rebuild after device recovery |

### Replacing the whole-arena snapshot later

Introduce one mutation gateway per category: geometry, child links, allocation, scroll-limit write-back and dependency publication. On first mutation of a record in the current transaction, push its old value to an undo log and stamp it with the transaction ID. Subsequent writes to that record do not duplicate the snapshot. Child transactions merge their earliest preimages into the parent on adoption. Defer slot recycling and irreversible callbacks until commit. Roll back in reverse order without invoking user code.

Four categories are converted: geometry, child links, allocation and scroll-limit write-back. The
dependency-publication category is partial: `layout_deps` is captured only when a pass rebuilds it,
while `layout_signal_handles`, `slot_deps` and the compose snapshot still copy eagerly. That
remainder is the open part of this section. Measured before deciding: the compose snapshot builds
in ~110–125 µs p50 on an 800-row root-compose frame (`compose-snapshot` in `docs/benchmarks.md`), about
7 % of that frame; the real application's compose graph is far smaller, so it stays eager until a
large-list root compose becomes the target.

Keep the current snapshot as a test oracle while converting writers. Inject an unwind after each category and compare observable state and pending work with the reference. An unconverted mutable access requires the conservative path before mutation. Do not try to reconstruct missing history after failure. The journal can replace snapshots only after every writer, including custom policies and subcomposition, is covered.

## 8. Drawing and optional layer reuse

Draw invalidation answers which content changed. It does not guarantee that only those pixels will be submitted. The default renderer keeps viewport culling and paints the complete visible scene into a fresh surface. A draw-only signal should avoid composition and layout even if every visible draw call must still run. No general dirty-rectangle renderer is required.

### 8.1 Boundary state machine

```text
Direct --eligible and budget available--> NeedsRaster
NeedsRaster --successful offscreen draw--> Ready
Ready --content, size or raster key changed--> NeedsRaster
Ready --compatible alpha or translation--> Ready + composite request
Ready --eviction, incompatible effect or device loss--> Direct
NeedsRaster --allocation or draw failure--> Direct + redraw request
```

A cache entry owns a GPU surface, device generation, content epoch, pixel extent, scale, color format, clip/effect inputs, outsets and last-use frame. Compute its bounds including shadows. Never sample a previous generation or an incomplete raster. If a child is flattened into a cached parent, propagate its pixel changes to that parent. If a child is composed independently, preserve the exact position of that boundary in draw order. Do not draw both the cached and live copies.

Transform-only reuse is permitted only when sampling quality, clipping and group opacity remain equivalent. Treat backdrop reads, destination-dependent blending, intervening siblings, unbounded effects and uncertain transforms as direct drawing until covered by pixel tests. Moving a layer must reveal the old background. The final composite always reconstructs the complete target; the swapchain is not a history buffer.

### 8.2 Budget and admission

Start disabled. Admit only explicit, bounded candidates and account for allocated pixel bytes, multisampling and temporary surfaces per window. Reject oversized candidates before allocation. Evict least recently used, unpinned entries and defer physical destruction until GPU work has retired. An evicted visible boundary draws directly that frame. A zero budget must reproduce the direct path. Track bytes, hits, misses, rasterizations, evictions and submit time. Reject the experiment if the whole-frame P95 regresses or the gain disappears when compositing and memory costs are included.

## 9. Worked traces and compatibility

### A. One label in a stable list

1. Row 17 reads its own signal during composition. The parent owns the ordering but does not read item labels. Two writes before the frame produce one pending row owner.
2. Resolve the entry and patch the text leaf. If text is identical, publish reads but skip the patch. If the text changed, invalidate paragraph and semantics caches.
3. Remeasure under the committed constraints. Equal size and alignment lines permit stopping at the leaf when no other parent input changed. A wrapped line instead invalidates the dependent column and the positions of following rows.
4. Repaint the containing boundary. Record scope executions separately from measured nodes and visible draw visits. A non-lazy list must not be presented as a lazy viewport benchmark.

### B. Scrolling a plain column versus a lazy list

A plain column may consume the offset at placement once the placement observer owns that subscription. Update child coordinates, clip, hit testing and semantics together. A lazy list also consumes viewport information to choose items: crossing an item boundary can legitimately request composition and measurement. Keep the current scroll modifier subscription until both paths have equivalent tests. Simply removing it is not a migration.

### C. Blink, external expose and multiple windows

A caret visibility write should request paint for the window holding the reader. No composition or measurement is needed for the blink alone. A second window with no such reader stays idle unless the platform requests a redraw. An expose or device reset still paints even with empty state queues. Until routing is complete, preserve the existing global redraw request rather than dropping a frame.

### D. Choosing where to read

An eager value such as `background(color.get())` reads during composition and remains a composition dependency. A future deferred brush callback would read during drawing. Do not silently reinterpret an already evaluated value. Likewise a placement callback may consume an offset, but a width callback that changes constraints still belongs to measurement. Callback APIs must establish safe ownership and retain the previous behavior for callers that use eager values.

## 10. Acceptance tests and removal gates

| Invariant | Reproduction | Required observation |
| --- | --- | --- |
| Preparation visits | One box and 100 leaves; initial, equal and changed width | 101, 0, 101 preparation visits; no wall-time assertion |
| Transaction rollback | Change both fling limits and abandon a prepared transaction | Both limits restored; measurement forced dirty for retry |
| No stale identity | Remove a queued child and reuse its arena slot immediately | Old work cannot mutate the replacement |
| Mixed invalidation | Dirty a parent, an independent child and a borrowed sibling | Correct inputs, no duplicate execution and no lost skipped child |
| Dynamic read set | Change a branch from signal A to B, then write A; repeat with a panic | Only committed reads change subscriptions |
| Concurrent publication | Write between subscription, sample and commit | Eventual latest output without a lost wake |
| Structural parity | Reorder keyed rows, move focus, remove and reinsert; compose twice before layout | Correct labels, focus, callback identities, remembered state and disposal count |
| Geometry parity | Resize, baseline-only change, RTL, nested scroll and overlay origin move | Same bounds, hit targets and position events as the reference |
| Paint parity | Compare direct and cached output across opacity, clip, blur, eviction and device reset | No stale pixels, double paint or missing background |

### Open-item dispositions

The replay gate runs twice in one process and twice as independent processes. The process half
re-enters the test binary with `--exact` and a marker environment variable, prints one snapshot line
per script step (normalized tree, side effects, bookkeeping counts) and compares the two child runs
with the in-process run. Composition determinism is therefore checked across process boundaries
without a second fixture executable; literal paint commands stay with `render_snapshot` and
`visual_matrix`, which own the renderer, and the composer fixtures carry no wall clock.

Three proposals in section 2 and section 4 are deliberately not built, because the mechanism they
replace does not exist here. `ScopeRecord`/`OutputRange` describe a retained output stream that is
spliced by anchors; winia’s output is the arena tree itself, rebuilt by materialize with keyed reuse
and patched leaf-first, so anchors would be a second representation of the child vector (section 2
already says to reuse that vector). An ordered Insert/Patch/Move/Remove list has the same problem:
structural change is applied by materialize’s child-vector rebuild, and the replay gate, the
structural-parity tests and the lifetime audit are what verify it. A container body is not a
separate composition boundary in this slot table: a read in a body belongs to the enclosing scope,
and the ordinary pass composes the root while clean groups Skip. Restarting that body alone needs a
per-scope replay model that does not exist; the fallback is covered by
`independent_label_falls_back_when_a_container_reads_the_same_state`. Reopen each of the three only
with the representation it needs: a separate output stream, or a scope-level recomposition model.

Restart owners are queued in document order: the batch resolves every owner first, then sorts
the targets by their preorder rank once per restart. A parent therefore restarts before its
children, and a run that changed two owners always reads them in the same order even though
`slot_deps` stores readers in a `HashSet`. The test
`independent_labels_restart_in_document_order` queues the second label first and still observes
the `a, b` read log with no root composition.

| Item | Disposition | Evidence |
| --- | --- | --- |
| Only place changed subtrees | Closed, not pursued | Every constraint change must re-measure: `test_a_write_during_measure_is_next_layout_batch` deliberately changes the maximum by one pixel so a measure closure with a side effect runs. Folding any node under changed constraints would skip that write, and no policy declares its measure pure. The safe subset is empty. |
| Paint boundary state machine | Deferred, needs a layer pipeline | The renderer draws one Skia surface per window. `NeedsRaster` and its siblings presuppose per-scope offscreen surfaces that do not exist, so a state machine now would be dead code. |
| Layer-reuse budget and admission | Deferred, needs a layer pipeline | Same dependency; the design already keeps reuse off by default and rejects a change on a whole-frame P95 regression, which cannot be measured without layers. |
| Layer pixel parity | Deferred, needs a layer pipeline | There is nothing to compare until cached layers exist. Reopen all three together with the first offscreen surface. |
| Scope records and output anchors | Closed, not pursued | The arena tree is the output; materialize rebuilds the child vector with keyed reuse and patches leaves in place. Reopen only with a separate output stream. |
| Ordered change list | Closed, not pursued | Structural change is materialize's child-vector rebuild; the replay gate, structural-parity tests and the lifetime audit verify it. Reopen only with a separate output stream. |
| Container-body restart | Closed, not pursued | A body read belongs to the enclosing scope and clean groups Skip; restarting it needs a per-scope replay model. The fallback has a test. |

### Migration order and cost model

1. **P0:** instrument work at its actual loops. The first probe covers layout preparation only.
2. **P1a:** maintain stable handle generations alongside current allocation and free paths. Cross-check the mapping after successful materialization and rollback. Do not change application behavior.
3. **P1b:** retain the plain-label path and measure descriptor visits and fallback reasons before widening it. Keep structural changes on the reference path until keyed edits and transition ownership pass differential tests.
4. **P2–P4:** migrate restart owners, phase reads and policy dependencies independently. Remove an old subscription only when its replacement is observed in a regression test. Retire global sweeps after the per-owner indices survive removal, movement, failed commits and same-frame retries.
5. **P5–P6:** evaluate optional surfaces independently of restart work. Delete rejected experiments. Remove compatibility paths only after the [plan](retained-runtime-plan.md) gates pass.

For `N` arena slots, `E` live read edges, `R` notified readers and `K` edits, the intended storage is proportional to `N + E` plus scope records and a fixed per-window surface budget. A write should route through its subscribers, not scan all `E` edges. Independent patches should visit the affected owners and `K` targets, plus queue ordering and dependency updates. Broad fan-out, vector splices, parent policy evaluation and uncached visible drawing may still cost linear work. Report these separately rather than attributing them to restart time.
