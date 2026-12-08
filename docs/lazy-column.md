# LazyColumn / LazyRow components (aligned with material3)

> Branch: `lazy-api` (branched from v2, containing the full LazyColumn/LazyRow mechanism + stickyHeader + contentPadding + reverseLayout + animateScrollToItem + duplicate key detection)
> Benchmark: Compose foundation `LazyColumn` / `LazyRow` (LazyDsl.kt / LazyListState.kt / LazyListMeasure.kt / LazyListScrollPosition.kt)

## 1. API

```rust
// LazyColumn (vertical) — see below
// LazyRow (horizontal): same builder, same LazyListState, same mechanism with the main axis swapped
LazyRow::new()
    .state(state)                       // can share the same state with LazyColumn
    .spacing(8.0)                       // main-axis (horizontal) spacing
    .modifier(Modifier)                 // usually fill_max_width/fill_max_height
    .items_from(list, |it: &T| it.id, |ctx, i, it| { ... })
    .items(count, |i| i as u64, |ctx, i| { ... })
    .items_plain(count, |ctx, i| { ... })
    .item(|ctx| { ... })
    .item_keyed(42, |ctx| { ... })
    .build(ctx);

// Scroll input: horizontal drag + fling on release, horizontal wheel/touchpad (dx),
// programmatic state.scroll_to_item(...) (anchor-authoritative — identical to vertical)
```

```rust
// Scroll state (preserved across recompositions)
let state = ctx.remember(|| LazyListState::new()).get();

LazyColumn::new()
    .state(state)                       // inject external state (remembered internally if omitted)
    .spacing(8.0)                       // item spacing
    .modifier(Modifier)                 // size/layout (usually fill_max_width/height)

    // Stable key iteration (recommended): the key is extracted from the data id — after insertions or removals at the front of the list,
    // the scroll position is preserved by key (aligned with Compose items(key=...))
    .items_from(
        list: Arc<Vec<T>>,
        |item: &T| item.id,             // stable unique key
        |ctx, index, item| { ... },     // item content
    )

    // count items + an index-based key factory
    .items(count, |i: usize| i as u64, |ctx, i| { ... })
    // keyless items (position is the key)
    .items_plain(count, |ctx, i| { ... })
    // a single item / a keyed single item
    .item(|ctx| { ... })
    .item_keyed(42, |ctx| { ... })

    // Main-axis content padding (aligned with Compose contentPadding): content is placed starting at before;
    // at natural scroll bounds the content stops at the padding (not flush with the viewport edge); after scrollToItem items still hug the top;
    // max_offset = before + Σ items + after - viewport (jumping to the end leaves after at the bottom)
    .content_padding(40.0, 40.0)      // (before, after), default (0, 0)
    // Cross-axis padding: shrinks each item's constraint width + items are placed starting at before
    .content_padding_cross(16.0, 16.0) // (before, after), default (0, 0)

    // Reverse layout (aligned with Compose reverseLayout): index 0 sits at the viewport bottom/right end —
    // chat style (newest message at the bottom); offset=0 shows the list start (item 0 at the viewport bottom),
    // scroll direction matches forward layout (increasing offset = toward the list end); after scrollToItem the item's **bottom** hugs the viewport bottom
    .reverse_layout(true)

    // Sticky header (aligned with Compose stickyHeader):
    // pinned at the viewport top while scrolling, content slides past underneath it; when the next header arrives it pushes the previous one
    // up and out. Keys must be unique across the whole list; registration order is unrestricted (drawn on top automatically)
    .sticky_header(1001, |ctx| { ... })  // typically: Text + background
    .build(ctx);

// Read the scroll position
state.first_visible();   // index of the first visible item
state.offset();          // pixel offset

// Programmatic scroll to a given index (item top aligned with the viewport; optional offset — aligned with Compose scrollToItem)
// Anchor-authoritative: no height cache/spacing needed; the request is consumed during measurement and the pixel offset is derived from the cache,
// sharing the same prefix function with placement → exact round-trip (no drift); out-of-range requests clamp to the end
state.scroll_to_item(50, 0.0);
// Animated scroll (aligned with Compose animateScrollToItem): Spring (damping 1.0 / stiffness 200,
// settling in ~300-400ms) scrolls smoothly from the current offset to the same target (also clamped to [0, max_offset])
state.animate_scroll_to_item(50, 0.0);
```

> **Key uniqueness**: keys must be unique across the whole list — a key collision in `item_keyed` / `items` / `items_from` /
> `sticky_header` panics at build time (aligned with Compose: key conflicts throw).
> Keyless items (`item` / `items_plain`) use their position as the key and cannot collide.

## 2. Core mechanics (aligned with the Compose lazy architecture)

### 2.1 Anchor scroll model

- Scroll state = `LazyListState`: pixel offset (the scroll input channel) + a derived anchor
  (first_visible_index / first_visible_offset — aligned with the Compose anchor-model semantics);
- Scroll input flows through winia's existing channel: the `vertical_scroll` / `horizontal_scroll` modifier
  + `apply_scroll_delta` (wheel/gestures, dual-axis: vertical consumes dy, horizontal consumes dx) →
  offset State → recomposition → the visible range is recomputed.

### 2.2 Stable keys and scroll position preservation (core requirement)

- `items_from` accepts a `key` factory (stable values such as the data id);
- build records the key of the current anchor item (`last_known_first_key`);
- When the list total changes (data added or removed), the key is reverse-looked-up to the new index and the offset recomputed —
  after an insertion/removal at the front, the previously visible item stays in the viewport (aligned with Compose
  `LazyListScrollPosition.updateScrollPositionIfTheFirstItemWasMoved`);
- ⚠ Correction happens only when the total changes — during normal scrolling an anchor change is the result of user scrolling and is never corrected
  (measured: correcting every frame drags the scroll back to 0);
- The total guard (`known_total`) lives **inside LazyListState**, not in a composition-level remember —
  when the state is held externally and reused across Composers (tests/multiple windows), a composition-level guard falsely fires every frame
  and drags the scroll back to 0 (measured: after a second render, offset=2000 → 0).

### 2.3 Interval content (IntervalList)

- `item/items/items_from` register as intervals (count + key factory + content closure);
- A global index is located through the intervals and converted into a section-local index (aligned with Compose LazyListIntervalContent);
- The key FACTORY and the content closure both receive the index INSIDE their own section (Compose's
  `items(count, key = { index -> … })`). A section registered after a sticky header therefore still
  hands them 0, 1, 2 … — a factory that indexes its data by that number works in any position, which
  it did not while the framework passed the GLOBAL index (measured: a sticky header before an
  `items_from` panicked with "the len is 50 but the index is 50"). A section WITHOUT a factory keys
  its items by their global index, so "the position is the key" stays unique across sections.
- Key queries: `key_of(global)` / `index_of_key(key)` — at rebuild a
  key→index HashMap is built for O(1) reverse lookup (aligned with the query semantics of
  Compose's NearestRangeKeyIndexMap).

### 2.4 Lazy measurement (composition-time estimate + measurement-time correction)

- **Composition time**: the height cache (measured + estimated 48dp) estimates the visible range [start, end] and only
  visible items are registered (including 4 prefetched items above and below); slot keys mix in the item key for cross-frame reuse/recycling;
- **Measurement time**: the custom `LazyListPolicy` measures children for real, writes back the height cache,
  and places in **content coordinates** (y = the prefix sum — scrolling is handled by the framework's scroll translate;
  a double offset would scroll the content out of the viewport, as measured);
- **Viewport height**: a finite constraint is written back directly; infinity (content-driven Column) falls back to the cache to avoid oscillation.
  ⚠ measure_node rewrites max_height to f32::MAX for ordinary scroll containers — the lazy container
  **skips** that rewrite (the policy controls child constraints explicitly) and keeps the finite max_height to get the real viewport:
  otherwise the clamped max_offset = content_h - vh is too large (fallback 600 vs a real ~500),
  jumping to the end overshoots and the last item is pushed out of the viewport bottom (measured bug);
- **Total content height**: the `LazyScroll` modifier marker + the measurement write-back →
  `apply_scroll_delta` uses it to compute max_offset (the framework gained `scroll_content_height`).
- **Programmatic jump (anchor-authoritative)**: `scroll_to_item(index, offset)` only stores the jump request
  (aligned with Compose `requestPositionAndForgetLastKnownKey` — the scroll position IS
  the anchor, and measurement composes from the anchor). build sets the composition anchor from the request; during measurement the pixel offset is derived from the **written-back
  height cache**, sharing the same `prefix_height` with placement and anchor resolution →
  the round-trip is exact: jumping 500 lands exactly at 500 (the old implementation: an empty cache estimated 48px per item vs the measured
  ~47.5px, and the error accumulated over 500 items → landing at 505, a measured bug). Out-of-range clamping happens at measurement time.
- **Inertial scrolling (fling)**: `ScrollState::fling(velocity)` / `LazyListState::fling(v)`
  — `push_fling`: exponential decay (`exponential_decay(4.2)`, aligned with Compose) + per-frame
  clamping to the scroll limits (stopping immediately at a boundary — aligned with Compose where a fling stops once its velocity is spent).
  The limits are written back at measurement time (lazy: `fling_limit = content_h - vh`; ordinary containers:
  measure_node computes the content height from the children's bottom); drag scrolling (while pressed, the scroll container's content follows the
  pointer; on release it flings with the least-squares velocity, aligned with Compose scrollable drag + fling);
  the wheel stays discrete (no fling); manual input automatically cancels an in-progress fling.
  ⚠ A limit of `0` is a **real value** (the content exactly fits = cannot scroll); "not measured" uses the `f32::MAX` sentinel.
  The two used to be conflated (the clamp read `if limit > 0.0 { limit } else { f32::MAX }`),
  so a container whose content exactly fits **would not drag but flung away on release** (measured: a three-item menu
  went offset 0 → 887). Ordinary containers and lazy were fixed in the same two places, with the regression test
  `dropdown_menu_does_not_fling_when_the_content_fits` (including the positive control "a menu that can still scroll does fling",
  so the test cannot pass vacuously).
  ⚠ The scroll **upper limit** must be computed from "the container's own height", not "the constraint value with padding removed": the content height
  includes the padding (children are laid out starting at pad_top), and mixing the two counts the vertical padding twice —
  measured: a 112×424 menu (20 items, 8dp padding) computed 568 while the real end is 552, leaving
  16px of dead space at the tail (a user asked "why is there so much blank space at the bottom"). Three sites were fixed together: the measurement-time fling_limit
  (`layout/node.rs`, horizontal included), the wheel/drag clamp (`apply_scroll_delta` in `app.rs`,
  switched to the node's `measured_size`). Regression assertion: when scrolled to the end, `offset == content height − container height`,
  and the last item's bottom edge == the container's bottom edge − 8dp.

### 2.5 Sticky header (stickyHeader, aligned with Compose LazyListMeasure's pinned handling)

- **Pinning**: the header's viewport position `final(i) = max(C(i) - s, 0)` — once scrolled past the viewport top it
  pins at 0 (content-coordinate placement = final + s; the scroll translate handles the viewport displacement);
- **Push-out**: adjacent headers constrain each other in reverse, `final(prev) = min(final(prev), final(next) - h(prev))`
  — when the next header comes within h(prev) of the top, the previous one starts sliding out and is fully pushed out once reached
  (the two headers sit flush; visually a merged band);
- **Draw order**: a pinned header must cover the content sliding underneath — the registration order places sticky
  items after ordinary items (children render in registration order); the children↔global index mapping uses an
  explicit `globals[i]` mapping (a start+i positional mapping no longer works);
- **The window includes the pinned header**: build walks back from the anchor to the last sticky item with C(i) ≤ s
  (the pin; at deep scroll positions the walk-back distance equals the current section length); then it searches upward for prev — it joins the
  window only if its bottom is still below the viewport top (C(prev)+h(prev) > s, i.e. it is in the push-out transition);
  the walk-back terminates early (nothing above can be visible);
- **Anchor semantics aligned with Compose**: while pinned, `first_visible_index = pin` and
  `first_visible_offset = 0` (written back by the policy at measurement time — Compose's
  firstVisibleItemIndex is exactly the pinned header); unpinned, the natural anchor applies;
- **Composition count**: only the items in the window plus pinned/transitioning headers, never the whole list (a 100-item list
  still composes ~50 items at deep scroll).

### 2.6 Main-axis/cross-axis padding (contentPadding, aligned with Compose contentPadding)

- **Main-axis before/after**: content is placed starting at `pad_before` (every prefix computation
  starts from pad_before; anchor resolution and header pinning checks include before as well);
- **Boundary semantics aligned with Compose**: at natural scroll bounds the content stops at the padding (not flush with the
  viewport edge) — `max_offset = pad_before + Σ items + spacing + pad_after - viewport`;
  the jump offset of `scroll_to_item` includes before (`pad_before + prefix + requested offset`),
  and after a jump the item still hugs the viewport top — the padding only takes effect at natural scroll bounds;
- **Sticky interaction**: the pinned header pins at `pad_before` (viewport coordinates), not at 0
  (`final(i) = max(pad_before + C(i) - s, pad_before)`);
- **Cross-axis before/after**: each item's constraint width `max -= cb + ca` (items get compressed), and items are placed starting
  at `cross_before` (`A::with_cross_max` rewrites the constraint axis-independently).
### 2.7 Reverse layout (reverseLayout, aligned with Compose reverseLayout)

- **Mirrored layout**: index 0 sits at the main-axis end (LazyColumn = bottom) and the largest index at the start.
  The implementation is a mirrored coordinate model: anchor / visible range / pin walk-back / jump / clamp are all computed in "mirrored
  coordinates" (the formulas are identical to the forward case); only two conversions exist:
  - **Placement**: content coordinate = `content_h - mirrored position - item height` (sticky headers mirror the same way);
  - **Render translate**: `scroll_origin = content_h - vh - offset` (instead of offset) —
    the `LazyScroll` modifier gains a `reverse` flag → `LayoutNode.scroll_reverse` →
    the render scroll-translate branch;
- **Offset semantics unchanged**: 0 = list start (item 0 at the viewport bottom), max = the end; the scroll direction
  matches the forward case (wheel/drag/fling/scroll_to_item all need no changes);
- **scroll_to_item mirrored semantics**: the item's **bottom** hugs the viewport **bottom** (forward = the item top hugs the viewport top) —
  the same formula (`offset = before + prefix + requested offset`), the semantics mirror automatically;
- **firstVisible aligned with Compose**: in reverse, the anchor is the item at the viewport **bottom** (the index-0 side),
  and `first_visible_offset` is measured from the bottom (the mirrored formula is isomorphic to the forward one);
- **First-frame consistency**: after measurement `content_height` is synced back to the node field (the top of measure_node
  reads the previous frame's value) — otherwise the reverseLayout first frame translates wrongly (the whole content is pushed out of the viewport).

### 2.8 Animated scroll (animateScrollToItem, aligned with Compose animateScrollToItem)

- `LazyListState::animate_scroll_to_item(index, offset)`: the same anchor authority as `scroll_to_item`
  (the jump_request gains an animate flag) — consumed at measurement time, with the pixel target derived from the written-back cache
  (`before + prefix + offset`, including the reverse mirrored semantics), then
  `push_animatable(offset, target, Spring)` (default damping 1.0 / stiffness 200,
  settling in ~300-400ms, in the same class as Compose's scroll animations);
- The target is clamped to `[0, max_offset]` (consumption moved after the clamp); the animation and an in-progress
  fling/animation replace each other (push_animatable's retarget inherits the velocity).
### 2.9 Same-frame coverage when the viewport grows (same-frame window coverage)

The window is chosen in `build` from the viewport the PREVIOUS measure wrote (2.4). On the frame the
viewport GROWS that window is short — the items the new bottom needs were never composed, and no amount
of measuring can add them. The frame is CONVERGED instead of showing an empty region until the next one.

- **The measure asks.** After writing the height cache back, `LazyListPolicy::measure` computes the range
  the REAL viewport needs (`visible_range` with the anchor it just resolved) and compares it against the
  range it was handed (`globals`). When the window does not cover it, it calls
  `composer::request_compose_after_layout()`.
- **The frame handler converges.** `PerWindow::recompose_layout_render` runs compose + layout, and while a
  request is outstanding composes and lays out again (capped at 8 passes). The request is cleared once at
  the start of the frame, so a request raised on a frame that hit the cap cannot cost the next frame a
  compose it did not need. Top-level overlays (dialogs, popups — their own composers) get the same
  treatment inside `layout_overlays`, each consuming the request right after its OWN layout, which is what
  scopes it to that composer: an overlay that asks nothing leaves the flag clear for the next one.
- **Why a REQUEST and not "composition is pending".** A measure writes back derived values too
  (`first_visible_index` / `_offset`), and those are pending on nearly every scrolling frame, so
  converging on the pending-state query alone doubled the frame's compose + layout — measured on a 800-row
  list scrolling one row per frame: 2 passes on 4 of 5 frames. With the request, a scrolling frame stays
  at one pass.
- **Cost shape against the height ESTIMATE (fixed).** The window walk used to assume a flat
  `LAZY_ITEM_ESTIMATED_HEIGHT` (48px) for every item it had never measured, so rows SHORTER than that made
  the composed window come up short and the frame asked for the extra pass. Measured with 24px rows (half
  the estimate), compose+layout passes per frame, and on a cold jump in `lazy_column_demo` where every row
  in the window is unmeasured:

  | rows per frame (24px rows) | 1 | 4 | 10 (240px) | 25 (600px) |
  |---|---|---|---|---|
  | before | 1 | 1 | 2 | 3 |
  | after | 1 | 1 | 1 | 1 |

  | cold jump (`lazy_column_demo`, release) | frame total | compose (all passes) |
  |---|---|---|
  | before | 6986 µs | 4682 µs |
  | after | **1885 µs** | **963 µs** (= first compose 425 + layout 537) |

  The window walk uses `ItemHeightCache::coverage_height`: for an unmeasured item, the MEDIAN of the measured
  ones, clamped to `[estimate/2, estimate]` (never above the flat estimate — being wrong upward is what
  shrinks a window — and never below half of it, so stray 1px items cannot blow a window up by an unbounded
  factor). **Every coordinate walk uses it**, not just the window: `prefix_height` and `anchor_from_offset`
  (the two functions that convert between an index and a pixel offset), the measure's content-height sum and
  the sticky-header walks. They have to agree — a mismatch makes the two conversions stop inverting each
  other, so `build` opens a window at one position and the measure resolves another, which costs a compose
  round to repair. `height` keeps its own meaning (the flat estimate) and is what the cache's tests pin.
  This only changes behaviour where a walk reaches unmeasured items — a warm frame walks over measured ones,
  and an empty cache has no median.
  `the_coverage_estimate_keeps_every_scroll_frame_at_one_pass` (every scroll shape AND every jump, in range
  or past the end, at one pass), `the_coverage_height_follows_the_measured_rows_within_bounds` and
  `jumps_land_exactly_on_their_index_with_a_partially_measured_cache` pin it. A jump past the end also
  clamps its request in `build` with the `max_off` the last measure wrote, instead of leaving the measure to
  move an anchor the window was opened at (`docs/frame-cost-probe-round.md` §4b has the pass counts for both
  steps: 3 -> 2 by the clamp, 2 -> 1 by the shared pricing).
- **The tests render the frame the app draws.** `render_lazy`/`render_lazy_state` run compose + layout and
  then again while the measure asks (`take_compose_after_layout`), because a single pass is not what a user
  sees when the measure finds the window short — the app converges it within the frame (`docs/
  frame-cost-probe-round.md` §4b).
- **Measured** (`layout::lazy::tests::the_window_that_misses_its_viewport_asks_for_a_same_frame_compose`,
  compose + layout passes per frame): first frame 1, settled frame 1, resize 400 -> 2500 **2**, a fresh
  composer's first frame 3, scrolling one row per frame `[1, 1, 1, 1, 1]`. The acceptance test
  (`the_frame_the_viewport_grows_on_already_covers_the_new_bottom`) renders the resize frame ALONE and
  checks the bottom 60px for text: `covered=false` without the convergence (control — the defect 2.4 used
  to have) and `covered=true` with it.
- **Measured through a real window** (UI test `a_resize_frame_covers_its_new_viewport_within_one_frame`,
  fixture `lazy_resize`, via the `fp` debug command = compose+layout rounds per rendered frame): resizing
  a window-sized `LazyColumn` 400x300 -> 400x900 gives `frames: 2, multi: 1, passes: [2, 1]` — the FIRST
  frame after the resize ran two rounds, i.e. it caught up with its own measurement. Scrolling gives
  `frames: 3, multi: 0, passes: [1, 1, 1]`. This is the part the unit tests cannot reach (the frame
  handler's own loop), and the round count is the only observable that separates "one frame, two rounds"
  from "two frames, one round each": the second is what the same test reports with the convergence
  disabled (`multi: 0, passes: [1, 1, 1]`) — the lag restored, and the test red.
- **Not how Compose does it.** Compose's `LazyLayout` composes its items during measurement
  (`SubcomposeLayout`), so it never has this frame. winia's `subcompose` cannot carry that: it parks ONE
  composition per measure, the policy receives only the composed root's size, and adoption happens after
  the whole tree has been measured — so a policy cannot compose, measure and place a set of items itself.
  Moving item composition into a subcomposition is also how item state reads would end up registered on the
  inner composer. See "4. Differences from Compose".

## 3. Framework extensions (added by this component)

| Item | Location | Description |
| --- | --- | --- |
| `ModifierElement::LazyScroll` | modifier.rs | marker for the lazy content's main-axis size (shared by height/width, with an added `reverse` flag) |
| `Modifier::lazy_scroll_reverse` / `is_lazy_scroll_reverse` | modifier.rs | reverseLayout marker/query |
| `LayoutNode.scroll_reverse` | layout/node.rs | reverse translate flag (written back during measure) |
| Post-measure content-height sync | layout/node.rs | the policy writes content_height → the node field after measuring (correct reverse translate on the first frame) |
| `Modifier::lazy_scroll(content_height)` | modifier.rs | convenience constructor |
| `LayoutNode.scroll_content_height` | layout/node.rs | total content height (used for lazy scroll clamping) |
| `LayoutNode.scroll_viewport_width/scroll_content_width` | layout/node.rs | horizontal counterparts |
| `apply_scroll_delta` dual-axis | app.rs | vertical consumes dy, horizontal consumes dx; only a non-zero delta is consumed (prevents a node hit earlier in the DFS from swallowing an axis) |
| `HorizontalScroll` stores the full ScrollState | modifier.rs | symmetric with VerticalScroll (offset/progress/fling limits) |
| Horizontal input | app.rs/debug.rs | wheel dx, drag x-axis samples, fling; stdin `s dx dy` |
| The full `ScrollState` goes into the modifier | modifier.rs | VerticalScroll stores the entire ScrollState (offset/progress/fling limits) |
| `push_fling` + Decay clamp | animation.rs | fling-specific: a boundary clamp stops it dead |
| Drag scrolling + fling trigger | app.rs | DragScroll session + velocity samples → fling on release |
| Non-lazy content-height computation | layout/node.rs | children bottom → scroll_content_height + fling_limit |
| `request_compose_after_layout` / `take_compose_after_layout` | core/composer.rs | A `MeasurePolicy` asks the frame to compose again after this layout (the window it was handed cannot fill the viewport it is measured in); thread-local, consumed and cleared by the frame handler |
| same-frame convergence | app.rs | `PerWindow::recompose_layout_render` composes and lays out again while a request is outstanding (cap 8 passes) — see 2.9 |

## 3a. layoutInfo (Compose's `LazyListState.layoutInfo`)

```rust
let info = state.layout_info();          // Arc<LazyListLayoutInfo>, tracked read
for item in &info.visible_items {        // the items intersecting the viewport
    // item.index, item.key, item.offset (viewport coords), item.size
}
info.viewport_start_offset;              // -before_content_padding
info.viewport_end_offset;                // viewport main size + after_content_padding
info.total_items;                        // the data count
info.viewport_size;                      // (w, h) of the lazy node
info.vertical; info.reverse_layout; info.rtl;
info.mirrored();                         // reverse_layout ^ (horizontal && rtl)
info.is_fully_visible(item.offset, item.size);
```

Compose's contract, kept as is: an item's `offset` is its main-axis start RELATIVE TO THE LIST, so it
is negative once the item is scrolled past the leading edge, and `viewport_start_offset` is
`-before_content_padding` so the padding area still counts as visible. Only the items that INTERSECT
the viewport are listed — the composition window also covers `beyond_bounds` entries on each side, and
those are not visible. A mirrored list (a `reverseLayout` column, an RTL row) reports MIRRORED offsets,
which is what makes the list's own geometry answerable for custom snapping or a scrollbar.

The snapshot is written at the end of every measure pass, so a composable that reads it is woken by a
scroll; `cargo run -p winia --example lazy_layout_demo` card 4 prints its visible range from it, and
`tests/ui_lazy_test.rs` asserts that the text changes after a drag.

## 3c. Accessibility

The list is a COLLECTION: the list node declares `CollectionInfo` (rows for a `LazyColumn`, columns for
a `LazyRow`, counted from the data total) and every composed row declares `CollectionItemInfo` with its
data index, so a reader announces "row 3 of 200" instead of walking an anonymous stack. The declarations
travel through the semantics tree and the debug JSON; see `docs/semantics.md` §Collections.

The list also offers Compose's `ScrollToIndex` (`ScrollToIndexAction`), wired to `scroll_to_item` — so a
reader asking "bring item 50 into view" takes exactly the path a programmatic jump does. A bridge
queues `UiAction::ScrollToIndex { node, index }` and the frame loop invokes it off the live tree; the
debug channel's `si <index>` drives the same path in tests.

The list also offers Compose's `IndexForKey` — a key → index query wired to the key map it rebuilds
each frame, which is how a reader finds an item again after the data changed. Unlike ScrollToIndex it
is a pure query: no dispatch, the caller invokes it on the node.

What is still missing for a full screen-reader experience: the Windows bridge's item-container
pattern (`FindItemByProperty`), so a client can find an item the list has not realized yet.

## 3b. RTL, and the unbounded cross axis

A HORIZONTAL list mirrors its main axis under RTL: `mirror = reverse_layout ^ rtl`, and the same
value is used for the placement mirroring and for the scroll modifier's translate, because the two
have to agree or the content is drawn a viewport away from where it was measured (Compose's LazyRow
starts at the right edge in RTL; `TabRow`'s scrollable reaches the same flag through
`horizontal_scroll_reverse(is_rtl)`). A VERTICAL list keeps its main axis — RTL must not reverse a
column — but mirrors its CROSS axis, so `content_padding_cross`'s "before" is the right edge and a
narrow item hugs it.

An unbounded cross axis (a lazy column inside a horizontal scroll) reports the WIDEST CHILD plus the
cross content padding instead of the framework's `f32::MAX` sentinel: 3.4e38 poisoned the scroll
container's content width, hit testing and any scrollbar built on it.

Verification: `cargo run -p winia --example lazy_layout_demo` — every list holds 200 entries, so it
actually scrolls; the same UI is fixture scenario `lazy_layout`, driven by `tests/ui_lazy_test.rs`
(RTL row/column geometry off the real window, the bounded width of the unbounded case, a drag on the
row and on the column, and the ambient-direction flip), with unit pins in
`layout::lazy::tests` (`an_rtl_row_runs_right_to_left`, `an_rtl_column_right_aligns_its_items`,
`an_unbounded_cross_axis_reports_the_widest_item`, and the defensive normalisation cases).

## 4. Differences from Compose

- winia's composition is imperative (`build` registers nodes outright), so there is no Compose
  `LazyLayout` measure-time composition: the window is estimated in `build` and corrected in measurement.
  When a viewport GROWS, the compose that would window the new size has already run for that frame, so the
  measure asks for one more and the frame handler converges within the frame (2.9). Item heights that were
  only ESTIMATED can still leave the window short after a measurement, and that shortfall takes the same
  path — so the "empty region" case is covered on the frame it appears, not the frame after;
- Keys are `u64` (Compose uses `Any`); no contentType/reuse optimization;
- stickyHeader is implemented (section 2.5); no animated item placement (future extension); reverseLayout is implemented
  (the mirrored model in section 2.7); animateScrollToItem is implemented (the spring in section 2.8); LazyRow is implemented (the same
  `LazyList<A: LazyAxis>` builder + an axis-independent `LazyListPolicy` — the main-axis abstraction is aligned with
  Compose reusing the same LazyListMeasure across axes);
- `index_of_key` is already an O(1) HashMap (built at rebuild);
- fling inertial scrolling: drag + exponential decay + boundary clamp (both vertical and horizontal);
- the viewport starts at a remembered 600px before anything has been measured (2.9: the first frame is
  then short and converges on that same frame);
- A horizontal scroll container's measured size = its content size (not the viewport) — mind this in fixture layout
  (the scroll container pushes following siblings off-screen, so tests must place the horizontal section first).

## 5. Running and testing

```bash
cargo run -p winia --example lazy_layout_demo   # RTL, the unbounded cross axis, an LTR control
cargo run -p winia --example lazy_ops_demo      # one list driven by buttons: keys, jumps, snap, lock
cargo run -p winia --example lazy_item_animation_demo   # item placement / fade-in / fade-out
cargo test -p winia --lib layout::lazy
# Integration (fixtures need the debug-server feature build):
cargo test -p winia --features debug-server --test ui_lazy_test
cargo test -p winia --features debug-server --test ui_test
```

Test coverage: IntervalList location/key mapping, height cache estimation/recording, anchor conversion (including
before padding), visible-range prefetch, stable-key scroll preservation across data changes; LazyRow pixel
tests (only visible items render horizontally, content changes after a horizontal scroll); stickyHeader pixel tests
(pinned at top while scrolling + anchor = pin, merged band/push-out during the transition, unbounded walk-back at deep scroll, bounded
composition count); contentPadding pixel tests (content starts at the before padding, the tail leaves
pad_after, sticky pinned at pad_before, cross-axis compressed items); reverseLayout pixel tests
(offset=0 puts item 0 at the screen bottom, the scroll direction matches forward, scroll_to_item hugs the item bottom to the viewport bottom,
out-of-range clamps at both ends); animateScrollToItem (the spring converges to the same target as scroll_to_item);
duplicate key detection (rebuild panic); integration: horizontal wheel (`s dx dy`) and horizontal drag +
fling (fixture_scroll).

## 6. Sources

The Compose files this module mirrors (all under
`reference/compose/foundation-1.13.0-beta01/commonMain/androidx/compose/foundation/lazy/`):

| Compose | what it decides here |
| --- | --- |
| `LazyList.kt` | the builder surface: `items`/`itemsIndexed`/`stickyHeader`, content padding, reverse layout, `userScrollEnabled` |
| `LazyListMeasure.kt` | the anchor model, the sticky walk-back, the placement rules, the snap step |
| `LazyListState.kt` | `firstVisibleItemIndex`/`Offset`, `scrollToItem`, `animateScrollToItem`, `canScrollForward/Backward`, `layoutInfo` |
| `LazyListItemProvider.kt` / `LazyListIntervalContent.kt` | the interval list and the key factory |
| `LazyListLayoutInfo.kt` / `LazyListItemInfo.kt` | `LazyListLayoutInfo` and `LazyListItemInfo` |
| `LazyListSemantics.kt` / `layout/LazyLayoutSemantics.kt` | `CollectionInfo`, `ScrollToIndex`, `IndexForKey` |
| `LazyListPrefetchStrategy.kt` | not implemented — the window is widened by `beyond_bounds` instead (section 4) |
