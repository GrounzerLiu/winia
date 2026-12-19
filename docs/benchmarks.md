# Benchmarks

```bash
cargo bench -p winia
```

`benches/recompose.rs`, one binary, no benchmark framework. It exists to answer one question with a
reproducible figure: **does a targeted update cost what the updated subtree costs, or what the whole
tree costs?**

Machine these figures came from: AMD Ryzen 9 8940HX, 15 GB RAM, `rustc 1.98.1`, Windows.
`cargo bench` uses the `bench` profile, and the run prints `debug_assertions = false` — load-bearing,
because the composer carries `#[cfg(debug_assertions)]` instrumentation that calls `std::env::var` per
skipped group. If that stamp ever reads `true`, every figure below is instrumented rather than
production and must not be compared with these.

The original notes below sometimes refer to the fastest of nine samples. The current `measure` helper
reports the median of nine sample averages instead: each sample times a batch of frames. These are not
per-frame percentiles, and previously recorded results should be read with their original methodology in
mind. The per-frame phase benchmark added below reports p50 and p95 separately.

> **What this document does NOT measure: everything outside compose and layout.** A phase-split
> measurement of a real app (`lazy_column_demo`, scripted interaction, release build) puts a frame's
> p50 at 1649 µs: compose 263 µs (16 %), layout 296 µs (17 %), Skia recording 155 µs (9 %), the
> surface's submit/present 361 µs (23 %), overlay/predraw 34 µs. The same figure on the CPU backend is
> 2051 µs with present at 303 µs, so present is a Windows cost common to both backends, not a Vulkan
> defect.
>
> Two consequences this document's arms cannot show. First, its tree is 53x this app's (800 rows
> against 15), so a figure here is a heavy screen's compose, not an ordinary frame's overhead. Second,
> and the reason it matters: the **compose tail** these rounds have been pricing — the per-frame walks
> and the reverse-graph rebuild — is **56.5 µs, 3.4 % of a real frame**, with the biggest single item
> (`reconcile_compose_deps`) at 9 µs. `docs/frame-cost-probe-round.md` has the per-section table on
> both trees, the phase split, and the two ablations that priced the whole-tree walks.
>
> **Where that investigation ended (summary of `docs/frame-cost-probe-round.md`).** Every candidate
> that document priced is now closed, most of them by measurement rather than by opinion:
> `reconcile_compose_deps` 9 µs on a real tree (0.55 %); gating `prune_stale_child_links` flat;
> `collect_live_keys`'s win a behaviour change, not a skip; the "every node measured twice" report a
> **probe defect** (it is one call per node per pass); the per-node modifier queries ~5 % of a measured
> call; the reuse-index walk −148 µs of an IDLE frame but **0 on the structural-change frames that are
> actually slow**; the present path 300–400 µs the same on Vulkan and on the CPU fallback, i.e. the
> platform's cost rather than the framework's. The frame shapes that came out of it: idle ~1 ms, one
> row updated 1.65 ms, a jump (structural change) 1–3.6 ms, against a 16.7 ms budget at 60 Hz — with
> the draw path, not compose or layout, the largest phase in the slow ones. Read that document before
> opening a new optimization round on the compose engine: there is no large defect left in it at these
> shapes, and the next honest step would be a different instrument (a policy-level split inside
> `measure`, or a profile of a real app's own workload) rather than another guess.

## What holds exactly: the scoping

The `entered` column is the point of the benchmark. It says how many of the tree's groups actually ran
— without it a fast timing could just mean nothing happened.

| scene (800 rows) | entered / frame |
|---|---|
| cold frame (fresh tree) | 800 |
| idle frame | **0.00** |
| one row's state moved | **1.00** |

Exactly one group re-enters, and an idle frame re-enters none, at every size (50 / 200 / 800 rows).
The claim that recomposition is scoped to the changed subtree is **true as stated**.

## The frame is O(tree), and now it is linear

Five rows in the fast column are µs/frame. Boxes = sized containers only; text = a `Text` per row.
These are the figures after the fixes in this document.

| rows | cold | idle | one row moved |
|---|---|---|---|
| 50 | 236 | 33 | 63 |
| 200 | 983 | 134 | 260 |
| 800 | 4594 | 597 | 1142 |

| rows (text) | cold | idle | one row moved |
|---|---|---|---|
| 50 | 715 | 46 | 77 |
| 200 | 4876 | 198 | 345 |
| 800 | 26168 | 1618 | 2326 |

The cold column has moved in the last three fixes: the twelfth stopped the arena growing by doubling,
the thirteenth removed the last per-node SipHashes, the fourteenth the per-container modifier copy — all
three are Enter-path costs, which is why the cold frame (every group entering) moves most and the idle
frame (no group entering) does not move at all.

16x the rows costs ~18x an idle frame and ~20x a one-row update. In the original figures recorded here
(before any of the fixes in this document) the same two ratios were 28x and 70x — the difference was a
quadratic term, and what remains is the per-frame walk over the tree, which is what the design says it
is. Entering ONE group still does not make the frame cheap: the walk that finds that group is the frame.

Eight runs were taken for these figures (the machine was loaded for some of them — its text cold frame
read 38-42 ms against 26 ms, and noise only ever ADDS time), so each cell above is the fastest of the
eight. The text scene is also intrinsically the noisier of the two, so a single text figure should not
be read as precise.

The breakdown at 800 rows (boxes) says where it goes:

| | compose | layout |
|---|---|---|
| idle | 421 | 218 |
| one row moved | 832 | ~320 |

and the control that splits composition's extra into "the walk" and "the update" — a state the
CONTAINER reads moves, so the container re-enters and the row loop runs while every row's own parameter
is unchanged:

| compose, boxes 800 rows | fast sample | groups entered |
|---|---|---|
| idle (container Skips, so the loop does not run) | 421 | 0 |
| container dirty, every row Skips | 835 | 0 |
| one row dirty (the same loop + one rebuild) | 839 | 1 |

The loop over 800 rows costs **~450 µs**, and re-entering one row inside it costs **nothing measurable**
(~4 µs here, i.e. run-to-run noise). The update is free relative to the walk that finds it. The loop's
own cost has come down from ~490 µs as the per-node costs the later rounds removed stopped being paid
800 times over, and the twentieth round cut another 5% of it (a hasher the convergence pass was still
paying for); its internal breakdown is instrumented and therefore only indicative (the thirteenth,
sixteenth and twentieth rounds' sections explain why: a probe that costs ~35 ns per point dominates a
bucket whose calls are ~50 ns, and on Windows a clock pair has a 20-40 ns floor of its own).

### Correction: the 5 ms was NOT the Skip decision

An earlier version of this document (and the work that followed it) attributed the one-row update's
extra ~5 ms to "799 Skip decisions at ~6 µs each". **That number was wrong in the same way the layout
artifact further down was wrong: it came from dividing a section total by a count.** The phase split
showed 5.0 of 5.2 ms inside the content closure, the closure contains the row loop, the loop runs 800
times — and the quotient was read as a per-iteration cost without ever measuring an iteration.

Measuring the iteration says otherwise. With a temporary per-call profiler (`WINIA_SKIP_PROF`, kept as
`target/probe/skip_prof.patch`), at 800 rows with one dirty row:

| per call | before the fix | after |
|---|---|---|
| `State::get` (the loop's read) | **6221 ns** | **105 ns** |
| `changed()` (param declaration) | 284 ns | 75 ns |
| `start_restartable_group` (slot lookup + Skip decision + slot writes) | 587 ns | 323 ns |
| `next_key()` | 124 ns | 48 ns |
| the whole frame's 800 reads | **4989 µs** | 84 µs |

The 6 µs was a **read**, not a Skip decision: 800 reads cost 5.0 ms of a 7.4 ms compose. The Skip
machinery was ~1.1 µs per row all along (~0.9 ms for the loop), so attacking it first would have bought
very little.

### The mechanism: quadratic subscription bookkeeping

`State::get` records a dependency, and `ComposerSubscription::subscribe_signal` — the "is this signal
already tracked?" step — **scanned every signal the composer had ever read, twice per read** (`retain`
plus `any`, each with a `Weak::upgrade` per entry). A list of N rows reading N states therefore cost
O(N²) weak-pointer upgrades per frame: at 800 rows, 800 × 800 × 2 ≈ 1.3M, ~5 ms. The scan's answer was
almost always the same (`yes, tracked`) — it asked a membership question of a container that had no
index.

### The fix

`ComposerSubscription::signals` is a `HashMap<StateId, Weak<StateSignal>>` keyed by signal id, so the
question is a hash lookup and the answer is stored once per signal. Dead entries (a dropped State's
weak) are overwritten on the next read of that id, and dropped by the per-frame `retain_signals` and by
`unsubscribe_all` at teardown — the two places that already iterated the container for real work.

| arm | before | after | |
|---|---|---|---|
| one row updated, 800 rows (boxes) | 7701 µs | **2746 µs** | -64% |
| cold frame, 800 rows (boxes) | 9716 µs | **7156 µs** | -26% |
| idle frame, 800 rows (boxes) | 1998 µs | **1927 µs** | flat, as it should be |

("before" is the state after the layout-transaction fix, so the two compose: 11393 µs → 2746 µs on the
box one-row update, -76% overall. The text scene moved the same way — at 800 rows, one row updated
14315 µs originally and 3897 µs now, cold 43581 µs and 28440 µs — but its "before" there is the
original figure rather than post-layout-fix, so it is quoted here rather than tabulated.)

Two regression tests came with it, of two deliberately different kinds:

* `repeated_reads_track_one_entry_per_signal` — deterministic, pins the container's shape (repeat reads
  must not grow it).
* `reading_many_states_does_not_rescan_every_tracked_signal` — a **ratio**, deliberately loose: 40x the
  states may not cost more than 200x the time. Linear work measured ~40x, and the old shape was verified
  to fail it by reinstating the scans (774 µs vs 1.004 s, a 1300x ratio). It is in the suite because this
  defect was invisible to every correctness assertion in the repo.

### A second fix, from the round before this one: the layout transaction's fields

`LayoutTransaction::new` runs on every `layout()` call and snapshots the arena so a panic mid-layout can
roll back. It used to snapshot each node's `modifier` (a `Vec`, and through a `TextContent`'s `String` a
string per text node) and `children` (another `Vec`) — fields layout cannot touch, because they are
composition products written by `materialize` while composing, and the transaction's lifetime sits
inside `layout()`. At 4001 nodes the phase split put that clone at 1.2 ms — larger than measurement
itself (measure: 115 µs, `collect_nodes`: 700 µs, transaction: 1200 µs).

Snapshotting only the fields layout writes took an 800-row idle frame from **3452 µs to 1998 µs (-42%)**
and a one-row update from **11393 µs to 7701 µs (-32%)**, with the full library suite green. The fourth
fix below replaced the next-most-expensive part of the same snapshot, the two whole-tree maps.

### A third fix: don't rebuild a graph that did not change

The same shape of defect, one level up. Both `reconcile_compose_deps` and the layout tail derive the
reverse dependency index (`slot_deps`, `layout_deps`) from the forward one (`compose_slot_reads`,
`layout_slot_reads`) by clearing it and rebuilding it from scratch — and they did that on every frame,
including the frames where the forward graph is exactly what it already was. That is the common case:
an idle frame records no reads at all (`recorded=0`, verified with the profiler), and the frame where
one row's state moved re-records the *same* 800 reads, so the set is unchanged.

Both now compare the new read set with the stored one per entered slot (and watch for dead-slot removals)
and only rebuild when something actually moved. `cleanup_signal_subscriptions` still runs every frame
from the layout path with the union of both graphs, so the subscriptions are still pruned exactly once
per frame.

| instrumented bucket, boxes 800 rows | idle compose | one row updated |
|---|---|---|
| reconcile (rebuild + cleanup) | 110 µs → **3.9 µs** | 190 µs → **131 µs** |
| frame-level figure | within noise (±10%) | within noise (±10%) |

The frame-level effect is **inside this machine's run-to-run noise**, and that is worth saying plainly
rather than quoting one lucky run: the profile is the evidence here, not the headline timer. The
reason it is still worth keeping is that the rebuild's cost is proportional to the *dependency graph*,
not to the work the frame did — the bench's own graph is small (one slot reading 800 states), where a
real screen has many slots each reading several, so the same guard removes a larger figure there.

### A fourth fix: layout's two whole-tree maps

`LayoutTransaction::new` snapshots the composer so a panic mid-layout can roll back. Two of the things it
snapshotted are maps layout is about to rebuild anyway — `prev_nodes` and `prev_node_by_key` — and it
CLONED them. The clone was a deep copy of every node's `CachedNode`: a `Modifier` (a `Vec` of elements,
some holding strings) and a `RefCell`, four thousand times over, on a frame whose actual measurement
folded in 0.04 µs. The rebuild immediately clears both maps, so nothing reads their old content while the
new one is built; the snapshot needs them only for rollback. Moving them (`mem::take`) is therefore
equivalent and removes the copy — with the one caveat that the map being rebuilt now starts with no
capacity, so `collect_nodes`/`collect_node_keys` reserve up front instead of letting a `HashMap` grow
into 4000 entries (that growth was measured at 128 µs, more than the clone the move removed).

While in there, a second piece of the same kind: both collects cloned each node's `children` `Vec` to
satisfy the borrow checker while recursing. Copying one `usize` out of the arena ends the borrow just as
well, so the clone — one heap allocation per node, per frame — went away.

| instrumented bucket, boxes 800 rows, idle layout | before | after |
|---|---|---|
| `LayoutTransaction::new`: `prev_nodes` clone | 149 µs | **0.03 µs** (a `mem::take`) |
| `collect_nodes` | 680 µs | **582 µs** |
| `collect_node_keys` | 261 µs | **226 µs** |
| **layout total** | **1230 µs** | **958 µs** |

| frame-level, boxes 800 rows | before | after |
|---|---|---|
| layout only, idle | 726 µs | **460 µs** (-37%) |
| idle frame | 1927 µs | **1572 µs** (-18%) |
| one row updated | 2746 µs | **2383 µs** (-13%) |
| layout only, every size re-measured | 1419 µs | **1162 µs** (-18%) |

Two regression tests came with it, and the first is the one that matters: the move is only correct
because rollback puts the maps back, and *nothing else in the suite would notice* if it stopped — a
missing entry does not panic, it silently fails the next frame's Skip and rebuilds the subtree.
`test_layout_panic_restores_cached_node_maps` drives a measure panic, then asserts both maps still hold
the previous frame's keys and that the frame after the retry can Skip. It was verified to FAIL with the
restore disabled, and it had to be built carefully: the first two versions armed the panic on a code path
that never ran (a leaf whose slot is clean and whose layout is not dirty keeps its cached measurement —
the same "the test passed because nothing happened" trap this document keeps recording).

### A fifth fix: the frame cache carried a whole `Modifier` per node

`collect_nodes` rebuilds a per-node cache (`prev_nodes`) on every layout. Each entry was a `CachedNode`
holding a copy of the node's **`Modifier`** — a `Vec` of elements, and through every `TextContent` a
`String` — so a frame allocated and freed a `Vec` per node (and a string per text node) to keep data
almost nothing read. Under the per-call profiler, at 4001 nodes: **182 µs of an idle layout's
`collect_nodes`**, on a frame whose real measurement folded in 0.01 µs.

The modifier was read in exactly two places, both asking the same question — "is this node's text
different from last frame's, while the slot stayed clean?" (`Text` whose string is recomputed by a
parent that re-entered, `TextField` input). So the cache now stores what that question needs: a
`text_snapshot` — the content plus every style field that affects measurement or rendering (colour
included: an alpha 0→1 fade changes no size, and a folded measurement would keep painting the cached
paragraph transparent), or `None` for the thousands of nodes with no text at all.

| instrumented bucket, boxes 800 rows, idle | before | after |
|---|---|---|
| `collect_nodes`: `to_cached` + insert | 182 µs | **106 µs** |
| `collect_nodes` total | 339 µs | **282 µs** |

| frame-level, boxes 800 rows (best of two runs) | before | after |
|---|---|---|
| **layout only, idle** | 460 µs | **285 µs** (-38%) |
| idle frame | 1572 µs | **1458 µs** (-7%) |
| one row updated | 2383 µs | **2151 µs** (-10%) |

The isolated layout arm moves far more than the frame, and the difference is where the old design paid
twice: dropping a `CachedNode` with a `Modifier` inside it frees that `Vec`, so the cache's whole
lifetime (fill, then drop when the transaction commit replaces it) was allocation churn. The rest of
the bucket — 106 µs — is the `HashMap` insert of 4000 small entries, which is the next step if this
path needs more.

Two tests guard the semantics, and both were verified to fail when the behaviour they cover is
removed — which is the only reason to trust them:

* `test_text_content_change_remeasures` (pre-existing) fails with the comparison disabled: the reused
  leaf never re-measures (`w=0` both frames).
* `test_text_style_change_remeasures` (new) changes **only the colour** and requires the leaf to be
  dirty; it fails when `color` is dropped from the snapshot, which is the failure mode a
  fields-not-copied rewrite has.

**One honest negative result**: the UI suite does NOT exercise this path. With a freshly built fixture
and the comparison disabled, `click_updates_state_and_keeps_structure` and the three `text_field` tests
all still pass — the flows they drive make the text leaf dirty in some other way. The unit tests above
are the ones that cover it; the UI suite being green says nothing about it. (Checked that the fixture
really was fresh: `cargo test --test ui_test` does rebuild `target/debug/fixture_all.exe` — mtime
verified moving with a source edit — so a green UI run after a lib change is testing the new code.)

### A sixth fix: two per-node hash structures in `materialize`'s claim path

`materialize` walks the descriptor tree and, for every Skipped node, claims the cached arena node: it
looked the key up in `prev_node_by_key`, then looked it up AGAIN to remove it (a `.get` guarded by a
shape check, then `.remove().unwrap()`) — two hashes per node, 4000 times a frame — and marked the
claim in `reused_nodes: HashSet<usize>`, a third hash. Both are now one operation each: the key is
removed once (the shape check runs on the removed value and, in the rare mismatch case, the key is put
back so the compose tail still recycles its node), and the reuse marks are a bit vector over arena
indices — `contains` and `insert` are a shift and a test, which is what the tail's `free_node_skip` and
the shared-element detach need as well.

| frame-level, boxes 800 rows (best of two runs) | before | after |
|---|---|---|
| **compose only, idle** | 1123 µs | **992 µs** (-12%) |
| idle frame | 1458 µs | **1276 µs** (-12%) |
| one row updated | 2151 µs | **1992 µs** (-7%) |

The skip-recovery tests are the ones that cover this path (`test_skip_recovery_sig_mismatch_direct`
asserts the key survives a shape mismatch, which is exactly what the put-back has to preserve), and the
full UI suite passes with them.

### A seventh fix: a skipped subtree is claimed in place, not re-encoded

The largest single item in any composed frame was `materialize`, and almost all of it was spent
re-encoding a skipped subtree into descriptors and then walking those descriptors back into the arena.
The encoding was pure translation: the slot tree says what the subtree is, the descriptors copy that
statement node by node, and the walk reproduces a tree whose content did not change. Measured at 800
rows on an idle frame: **197 µs to build the descriptor tree + 193 µs to walk it**.

That is ~30% of the frame for a subtree where nothing changed, and the observation that removes it is
uncomfortable in how obvious it is: **the arena already holds the answer.** A skipped subtree is by
definition one whose content did not run, so its slots still describe exactly what the arena was built
from, and the arena's nodes for it are still there.

So `collect_desc_tree` now tries to keep the subtree where it is. It walks the SLOT subtree and the
ARENA subtree together, node for node (`SlotTable::try_claim_skipped_subtree`), and only if they match
exactly — every node's key resolving to exactly the arena child the parent lists at that position,
scopes hoisted the same way, in order — does it claim: mark the nodes reused, drop their keys from
`prev_node_by_key` (so the compose tail does not recycle them), and emit ONE descriptor carrying the
claimed index. The materializer then only attaches the node and applies the root's own payload.

Three properties make the claim provably a no-op beyond bookkeeping, and they are what make it safe:

* **Every slot in the subtree must be inert.** No `desc` left, no `skip_modifier`, no `skip_policy` —
  because the fallback's per-node work for those is not "reuse the node", it is "apply this payload and
  consume it" (`take()`), and skipping that would leave the slot in a different state for the next
  frame. The root is exempt: its payload is what the descriptor carries anyway.
* **Verification is node for node, not a count.** A count would accept a tree of the same size with a
  different shape; the walk compares identity and order at every level, which subsumes the shape check
  the fallback performs at skip boundaries.
* **A mismatch claims nothing.** Marks go to a scratch set, merged into the frame's reuse set only after
  the whole subtree verified, so the fallback always starts from an untouched arena.

| instrumented, boxes 800 rows, idle | before | after |
|---|---|---|
| `collect_desc_tree` | 197 µs | **100 µs** (now the verification walk) |
| `materialize_node` loop | 193 µs | **0.13 µs** (one attach per frame) |
| materialize total | ~390 µs | **~100 µs** |

| frame-level, boxes 800 rows (best of two runs) | before | after |
|---|---|---|
| **idle frame** | 1276 µs | **994 µs** (-22%) |
| one row updated | 2023 µs | **1652 µs** (-18%) |
| idle frame (text scene) | 2709 µs | **2213 µs** (-18%) |
| cold frame | 6472 µs | 6442 µs (untouched — a cold frame has nothing to claim) |

Two tests pin the halves that matter, and the second is the one that justifies the walk:

* `test_skipped_subtree_is_claimed_in_place` — an idle frame claims, and the arena keeps the SAME node
  indices in the SAME order (nothing was rebuilt); a second idle frame claims again.
* `test_stale_arena_shape_makes_the_claim_bail` — swaps two children in the arena by hand (the only way
  to reach a stale shape deliberately), then requires `skip_claim_bails >= 1` and the children to come
  back in SLOT order: the mismatch is noticed and the fallback repairs the tree. The children below the
  container are still claimed, which is the point of verifying per subtree rather than per frame.

#### Two failures this caused, and what they were really about

Both were places where the rest of the frame relied on `prev_node_by_key` being non-empty as a PROXY,
and the claim legitimately empties it on any frame whose whole tree was skipped:

1. **`test_layout_dep_survives_const_fold`**: `materialize` refills the index from the existing tree
   when it finds that index empty (a repair for compose-without-layout), so the compose tail then
   walked the refilled index and reported every claimed key as *removed* — which pruned a live slot's
   layout dependency and froze its animation. The drain now skips nodes marked reused: a node in this
   frame's tree was not removed, so neither its layout dependencies nor its `on_remove` are due.
2. **`test_same_frame_second_compose_retains_tree`**: that repair is the ONLY thing that lets a
   compose-without-layout reuse nodes instead of rebuilding them, so it cannot be skipped just because
   the index is empty. It is now skipped only when this frame's own claim emptied the index
   (`claims > 0`, where reuse is already guaranteed and the rebuild would be pure waste).

The first failure also cost a measurement until it was dealt with: with the repair firing on every
frame, the claim saved ~290 µs and paid ~100 µs of it straight back.

#### One thing the walk made worse before it got better

The claim's index bookkeeping first ran per claimed subtree (`retain` over `prev_node_by_key` inside
each claim). That is fine for one big skipped tree and quadratic for a list of small ones: the one-row
update went from 2023 µs to **3064 µs**, because 799 row claims each swept an 800-entry map. The sweep
is now one pass per frame, and the one-row figure is 1652 µs. Worth recording because the claim's win
is measured against the one-row frame as much as the idle one, and a list is exactly where a
per-subtree cost stops being cheap.

### An eighth fix: the prune's per-parent sets, and a premise that turned out false

`prune_stale_child_links` runs on every compose and checks one thing per node: that a parent's child
list has no duplicates, and that an unreachable parent keeps no list at all. It did the duplicate check
with a `HashSet` **per parent** plus a filtered `Vec` per parent — at 800 rows, ~1600 allocations per
frame to check lists that are almost always already correct, measured at **187 µs** of a ~1000 µs idle
frame.

It is now a generation stamp per node (indices are dense, so a `Vec<u64>` indexed by node index):
`stamp += 1` per parent, a child is a duplicate if its stamp already equals the current one, and a
parent whose list is clean never allocates or rewrites anything. The stamp is `u64` on purpose — it
increments once per parent per frame, so at 60 fps with 1000 parents a 32-bit counter would wrap in
about 20 hours of continuous running.

| instrumented, boxes 800 rows | before | after |
|---|---|---|
| `prune_stale_child_links` | 187 µs | **16 µs** |

| frame-level, boxes 800 rows (best of three runs) | before | after |
|---|---|---|
| idle frame | 994 µs | **852 µs** (-14%) |
| one row updated | 1652 µs | **1530 µs** (-7%) |
| cold frame | 6442 µs | 6026 µs (-6%) |

#### The premise I went in to check, and why it failed

The documented plan for this function was to make it **conditional**: "skipping it on frames that
entered nothing is plausible and unproven — what needs establishing first is whether a frame with no
Entered node can create a stale listing at all". So the first thing this round did was measure that,
with a temporary probe in the function that logged every frame it REPAIRED (and, in the second pass,
every frame in the low-entered band, so there would be a denominator) plus the thread name, which under
`cargo test` is the test name.

Over the full library suite: **121 repairing frames** (2079 logged in the band). Sorting them by how
much was entered:

| entered | repairing frames | of those, real scenarios |
|---|---|---|
| 0-2 | 5 | `components::snackbar` (tree torn down, `root=None`), `components::animated_visibility` |
| 4 | 1 | `components::animated_visibility::tests::siblings_survive_visibility_toggle` |
| 6-45 | 115 | every navigation, shared-element and lazy-scroll test |

The premise is false, and the counterexample is not a synthetic one: an `AnimatedVisibility` retiring
its subtree repairs a stale listing on a frame where **4** groups entered (its own content is gone,
its siblings are skipped, and only the tick that finishes the exit animation did anything). A rule of
"skip when `entered <= 2`" would have survived this suite and broken the first time that scenario
nested one group deeper. Given that this function's failure mode is a `[dup-key]` panic or a ghost that
paints nothing — and that the codebase's own comments record two rounds of exactly that — the
conditional was dropped and the function was made cheap instead, which needs no new precondition at
all and took the same 187 µs off the frame.

The probe is gone (it was temporary), and the measurement it produced is the reason this section
exists: **a premise can be checked cheaply enough that checking it is the first step, not a
justification for skipping the work.**

### A ninth fix: a hasher for the two layout maps, and a fusion that measured flat

The two maps layout rebuilds every frame — the node cache (`slot_key` → `CachedNode`) and the reuse
index (`slot_key` → arena index) — were `HashMap<u64, _>` with the std default hasher, i.e. SipHash-1-3
on a `u64` that the composer had ALREADY mixed. At 800 rows that is ~4000 inserts into each map per
frame, plus ~4000 lookups back in materialize.

They now use `SlotKeyMap`, whose hasher is `(key ^ (key >> 32)) * FIB`. The multiply is Fibonacci
hashing (one instruction); the xor before it is the part that matters, because a multiply propagates
bits upward only — the LOW bits of a product depend only on the low bits of its input, and hashbrown
indexes with the low bits while taking its control byte from the top 7. Folding the high half down first
gives both ends of the result a dependency on the whole key.

The hasher has a test, and building it was instructive enough to record. Two versions of that test were
wrong before one was sharp:

* v1 asserted the busiest bucket stayed within 4x the average. It failed — but the "failure" was my
  threshold, not the hasher: 800 keys in 256 buckets have a worst bucket around **9 even for sha256**.
  Recomputing the bound against a strong hash is what showed it.
* v2 (loosened to 20x) passed… with a **pass-through hasher** deliberately installed. The reason is
  worth knowing: `slot_key`s are pre-mixed by `mix_key`, so their low bits already spread, and a
  pass-through is injective — every distinct key gets a distinct hash. The test could not see the
  difference because it was measuring the same thing twice.
* v3 is the sharp one, and it tests the property the comment claims: take 256 key pairs that differ ONLY
  in bit 40 and compare the low 24 bits of their hashes. A pass-through collapses all 256 (the low bits
  are identical), a bare multiply collapses all 256 (it cannot bring bit 40 down), and the shipped
  hash collapses 0. The distribution half is kept too, explicitly labelled as "can only catch a total
  collapse".

| instrumented, boxes 800 rows, idle layout | before | after |
|---|---|---|
| both maps (cache + index) | ~300 µs | **~220 µs** |

| frame-level, boxes 800 rows (best of three runs) | before | after |
|---|---|---|
| **idle frame** | 852 µs | **757 µs** (-11%) |
| one row updated | 1530 µs | **1423 µs** (-7%) |
| compose only, idle | 830 µs | **784 µs** (-6%) |
| layout only, idle | 272 µs | **222 µs** (-18%) |

The compose column moving is the same hasher seen from the other side: `materialize` looks up
`prev_node_by_key` once per node and `prev_nodes` at every reused leaf.

#### The fusion that did not pay

The two maps were filled by two separate walks (`collect_nodes`, post-order so `dirty` bubbles up;
`collect_node_keys`, pre-order for the index). They visit the same nodes along the same edges, so this
round fused them into one (`collect_layout_maps`) sharing the duplicate-key failure path.

**Measured: within noise.** The reason is visible once stated: the second walk runs immediately after
the first over the same 4000 nodes and the same child vectors, so it is entirely cache-hot — the first
walk is where the memory traffic is. It is kept anyway (one traversal, one place where the `[dup-key]`
diagnostic lives, and no second signature to keep in sync), but it is recorded here as a null result
rather than dressed up as a win. The hasher is what the ~100 µs in the table above came from.

### A tenth attempt: skip the map rebuild when nothing changed — REVERTED

The largest item left on the layout side was the fused map walk (~220 µs per frame, ~29% of an idle
frame). The maps are a pure function of the arena tree, so a frame in which the tree did not change —
nothing entered, nothing measured — should keep them. That is the shape of every fix in this document
so far, and it was written, measured and **reverted**: the code is not in the tree, and this section is
what the attempt produced.

The reason is not that it was slow to write. It is that **"the frame changed nothing" is not a property
any part of this codebase maintains**, and the cache depends on node fields written by five different
subsystems. The signals the attempt added (`arena.structural_version` for identity, `materialize`'s
touch flag, the measurement keys for measurement) each looked sufficient, and each was refuted by the
test suite in turn:

1. **A layout with no root armed the validity flag while leaving the maps empty.** With the arena's
   nodes still present, a later frame whose root came back *without allocating* (a test assembling a
   tree by hand) passed the check with empty maps and kept them. 58 tests failed on that one line.
2. **`HashMap::drain()` empties the map.** The first version of "keep the index when the frame was
   untouched" kept nothing, because the loop that reclaims removed nodes had already drained it. The
   switch suite caught it (text vanished).
3. **`materialize` has an early-return path that never reaches `materialize_node`** — the frame that
   tears the tree down when the content produces no descriptors. `touched` stayed false while the whole
   tree went away: measured on the snackbar's teardown frame, six index entries, none of them reachable
   from the root.
4. **Focus is written outside compose and layout.** `focus_next`/`focus_prev` set `node.focused`, and the
   cache carries `focused`. Two UI tests that press Tab (the range slider's keyboard model, the modal
   overlay's) failed: a stale cache restored `focused: false` over the focus the app had just set. The
   debug-only equivalence check did not catch this one either, which is the important part — the net that
   had been catching the others has a hole of its own.

Every one of those was fixable, and after the first three the suite was green (1060 lib tests). The
fourth is what settled it: the list of subsystems whose writes the cache must observe is *open* —
materialize, measure, focus routing, shared-element retention, the reclaim path — and the cost of
missing one is silent stale state in the area whose comments already record two rounds of dup-key
panics and a ghost that painted nothing. The per-frame saving does not buy that.

**What the finding points at instead**, if this is ever attempted again: stop asking "did anything
change this frame?" (a global question nothing maintains) and make the cache invalidate **per node** —
the same marks that already work for identity. `reused_nodes` is the proof this is expressible: a bit
vector over dense arena indices, set by whoever puts a node into the frame. The same shape would work
for the cache: whoever writes a field the cache carries marks that node, and `layout` updates only the
marked entries instead of rebuilding all of them. That is local, it fails loudly (a missing mark leaves
one node's cache stale, not the frame's), and it does not need any new global invariant.

**The eighteenth round took a third route and closed the target: the cache was not kept at all.** Its
measurement first (the cache half of the walk cost ~200 µs of an idle layout, and two of its five readers
had never fired) showed the map was answering questions the arena's own nodes could answer — so the one
field a node did not carry moved onto the node, and the map went away. A design that has to keep a
duplicate in step is not the only way to stop paying for the duplicate.

### An eleventh fix: the live-key set, and the residue question behind it

`collect_live_keys` walks the whole slot tree at the end of every compose and builds a set of the keys
that are still part of the composition — ~4000 inserts at 800 rows. Instrumented, it cost **194 µs of
an idle frame**, which made it the largest single item left on the compose side. Both halves of that
were fixable:

* the set was a plain `HashSet<u64>` — SipHash again, on slot keys the composer had already mixed;
* it was built without a `reserve`, so a `HashSet` growing into 4000 entries rehashed everything several
  times on the way.

`SlotKeySet` (the cheap hasher, added with the ninth fix) plus a `reserve` sized from the slot tree's own
node count (`children_count`, which `end_slot` maintains) took it to **96-122 µs across two probe runs**.

| instrumented, boxes 800 rows | before | after |
|---|---|---|
| `collect_live_keys` | 194 µs | **96-122 µs** |

Splitting the walk from the insert showed where the rest goes: with the inserts skipped and only the
traversal (`visited` checks, the in-skip propagation, the child loops) it is **27 µs**. So ~90 µs is
inserting 4000 keys into a 32 KB table — cache misses, not hashing. That is the floor for any
hash-set-shaped answer, which is what makes the next question worth asking.

#### Is the set even necessary?

The set exists to answer a handful of lookups per frame (a read recorded against a slot that is no
longer live must be dropped). It is a set of `slot_key`s that are live — and "live" here means "composed
this frame, or inside a skipped subtree". If every slot still in the tree after `truncate()` were live,
the set would be exactly "the keys in the tree" and could be replaced by recording the keys that LEAVE
(the rare, small event), which needs no per-frame walk at all.

So that was measured, and the first answer was wrong twice:

1. **A probe over the whole library suite and the bench found zero residue** — no slot ever survived a
   compose unvisited while outside a skipped subtree. Tempting to conclude the replacement is safe.
2. A test written to *produce* residue found 9 slots on the first shape it tried… **all of them live**.
   It was counting after the frame, and materialize consumes the frame's markers (`desc` and
   `skip_modifier` are `take()`n), so a skipped subtree read afterwards looks unvisited and un-skipped.
   The count was an artifact of WHEN it was taken.
3. Counting at the right moment — inside `collect_live_keys`, via a test-visible counter — the first
   shape (a restartable group whose interior shrinks) reported **0**. Correct: a group that re-enters
   prunes its own children (`end_restartable_group`'s `retain(visited)`), so nothing is left behind.
4. A **scope** whose contents shrink is the shape that does it: a scope is visited, never skips, and
   never prunes (`end_scope` is `end_slot`), so the leaves that stopped being composed stay in the tree.
   That test now asserts residue > 0 (`test_live_keys_exclude_unvisited_slots`), which is what makes the
   replacement unsafe — and it is the same trap the tenth attempt fell into: a plausible invariant that
   the test suite simply never exercises.

| frame-level, boxes 800 rows (best of two runs) | before | after |
|---|---|---|
| **idle frame** | 757 µs | **666 µs** |
| compose only, idle | 784 µs | **682 µs** |
| one row updated | 1423 µs | **1328 µs** |

### A twelfth fix: two `reserve`s that were asking for two elements

The cold frame — every group entering, every node built and measured — had never been split by this
document's probes. It is the slowest path in the framework by far (6063 µs against an idle frame's 683),
so this round profiled it first and found two things.

**The arena grew into place.** `materialize` builds the frame's nodes by pushing into
`NodeArena::nodes`, and a `Vec` growing 0 → 4000 does it by doubling: ~12 reallocations, each MOVING
every node already in it. A `LayoutNode` is a large struct (a modifier plus a dozen cells), so that is
megabytes of `memcpy` per cold frame. It is now sized once, up front, from the slot tree's node count.

**And the number it was sized from was 2.** The first version of that reserve read
`root_slot.children_count` — and that field is written by `end_slot`, which nothing ever calls for the
ROOT slot, so it holds its constructor value of 1 forever. Both reserves built on it (this one and the
live-key set's from the previous round) asked for two elements and did nothing at all: the previous
round's win came entirely from the hasher that shipped with it, and its "reserve" was decoration. The
bound is now computed by summing the root's children's subtree counts, and a test asserts it against the
tree materialize actually built. That test was written against the buggy version first, where it reports
`the bound says 2 nodes but materialize built 9` — and its own first attempt asserted nothing at all,
because it re-composed a tree whose container had not changed, so the group Skipped and every shape
built two nodes.

| instrumented, cold frame, boxes 800 rows | before | after |
|---|---|---|
| `materialize`'s node loop | 1076 µs | **678 µs** |
| `collect_live_keys` | 116 µs | **69 µs** |
| **compose total** | 3821 µs | **3321 µs** |

**The `entered_compose_keys` set got the same treatment** as the live-key set: a `SlotKeySet` instead of
a plain `HashSet` (one insert per entering group — 4000 on a cold frame), and the dependency reconcile
now TAKES it rather than cloning it. Those are small next to the arena's memcpy, and their frame-level
effect is inside this machine's noise; the probe is what shows them, and the probe is where the numbers
above come from.

| frame-level, boxes 800 rows (best of eight runs) | before | after |
|---|---|---|
| **cold frame** | 6063 µs | **4829 µs** (-20%) |
| idle frame | 666 µs | **597 µs** (-10%) |
| one row updated | 1328 µs | **1262 µs** (-5%) |

Eight runs were needed because the machine was loaded for several of them (its text cold frame read
38-42 ms against 26 ms). Noise only ever ADDS time, so every figure here is the fastest of the eight —
the rule this document has used throughout, applied at a larger sample because this round's effect on
the idle frame is close to the noise floor.

### A thirteenth fix, and the content closure finally split

The cold frame's content closure was the largest bucket this document had never looked inside (1817 µs,
more than materialize and the whole layout pass). A probe on the entry points every node passes through
— `next_key`, `changed`, the two group functions, `start_node`/`end_node` — split it, boxes 800 rows,
3201 groups (one per row, per Row, per Column) and 8803 `changed` calls:

| content closure, cold frame | µs/frame | ns/call |
|---|---|---|
| `start_restartable_group` | **1441** | 450 |
|   of which `start_slot` | 359 | 112 |
|   of which the skip decision | 189 | 59 |
|   of which `prev_modifier` CLONE | **297** | **93** |
|   of which the `NodeDesc` write | 115 | 36 |
|   of which the params write, direction, pushes | ~340 | ~106 |
| `changed()` | 503 | 57 |
| `Box::new(policy)` at the call site (not inside the group) | 135 | 42 |
| `end_restartable_group` | 305 | 95 |
| `next_key()` | 212 | 66 |
| `end_node()` | 103 | 32 |

(These figures carry the probe's own `Instant::now` pairs — several per call — so they read high in
absolute terms. **The sixteenth round showed they read so high that the buckets sum to 2699 µs inside a
container measured at 1817 µs**, i.e. the probe dominates the per-call column and the table cannot be
added up. It names PLACES that cost something; the sizes have to come from removing a cause and watching
the frame, or from a standalone measurement. See that round's section.)

**The fix this round took is the bottom row.** `next_key`'s path counter and `start_slot`'s dirty check
were still `std::HashMap`/`HashSet<u64>` — SipHash on keys the composer had already mixed, in a path
that runs 3201 times per cold frame — and so were the `remember` counters. They are `SlotKeyMap`/
`SlotKeySet` now, the same substitution the ninth fix made for the layout maps and the eleventh for the
live-key set. Instrumented: `next_key` 212 → 153 µs, `start_slot` 359 → 327 µs.

| frame-level, boxes 800 rows (best of eight runs) | before | after |
|---|---|---|
| one row updated | 1262 µs | **1201 µs** |
| idle frame | 597 µs | 608 µs (noise) |
| cold frame | 4829 µs | 4981 µs (noise — see below) |

The idle and cold columns are within this machine's run-to-run spread, and that is worth stating rather
than hiding: the hasher swap helps frames with many ENTERS (a cold frame, a structure change), because
an idle frame never runs the group loop at all. The instrumented figures are the evidence; the
frame-level one only confirms the direction.

#### The three targets the split identified, and why none was taken this round

The probe's value is that it turned "content is 1817 µs" into three named candidates with sizes. All
three are redesigns in the skip decision — the highest-risk area in this codebase, whose comments record
two rounds of dup-key panics and a ghost that painted nothing — and each needs its own round with the
reasoning written down first:

* **`prev_modifier` clone, ~297 µs (93 ns/call).** Every Entering container clones its whole `Modifier`
  (a `Vec` of elements) into the slot so the NEXT frame can compare against it. Two ways out, and the
  difference between them is the point: (a) store a digest of the comparable params instead — but a
  hash collision then means "params unchanged" and the container Skips with a stale modifier, i.e. the
  one failure direction this code must not have; (b) compare against the arena node's modifier instead
  of storing one — the node IS holding last frame's modifier while compose runs (materialize has not
  run yet), so the answer is the same, but the node-index map is drained by materialize and refilled,
  so the same-frame-second-compose case has to be worked out before this is safe. (b) is the promising
  one: it removes the copy rather than approximating it.
* **`changed()` ~503 µs over 8803 calls (57 ns/call).** Each call boxes `param.clone()` into
  `pending_params` for the next frame's comparison, and walks the slot path to find the previous value.
  Removing the allocation means replacing `Box<dyn ParamValue>` with something inline — a redesign of
  the parameter mechanism, used by every component in the crate.
* **`Box::new(policy)` ~135 µs (42 ns/call).** Every container build boxes its policy fresh; the arena
  has a policy POOL for exactly this reason, and the pool is what `materialize` moves the box into. A
  version where compose allocates into the pool directly needs `NodeDesc` to carry a policy index
  instead of a box, which changes the policy pool's invalidation rules (a node's policy index is
  replaced when its type changes).

### A fourteenth fix: the skip decision reads the node instead of a copy of its modifier

The largest item the content-closure split named. Every Entering container cloned its whole `Modifier`
(a `Vec` of elements, plus any strings they carry) into the slot so the NEXT frame's Skip decision could
compare against it: ~93 ns per container, ~297 µs on a cold frame. The clone is gone, and so is the
field it filled (`Slot::prev_modifier` — one writer, one reader).

The comparison now reads the modifier off the ARENA NODE, found through `prev_node_by_key`:

```rust
match self.prev_node_by_key.get(&key) {
    Some(&idx) => modifier.param_eq(&self.arena.nodes[idx].modifier),
    None => false, // no basis for comparison: Enter, which is what a missing prev_modifier did
}
```

That is the SAME value, not an approximation. During compose the node still holds what materialize
applied last frame — materialize runs at the END of compose, and the only other writer of an arena
node's modifier is materialize itself (checked across the crate: every other `.modifier =` is a
component builder's own field). Which is why this was preferred over the tempting alternative of storing
a digest of the comparable parameters: **a digest can only ever answer "unchanged" wrongly**, and
"unchanged" here means the container Skips while keeping a modifier that no longer matches — the one
failure direction this code must not have. Reading the node removes the copy instead of approximating it.

#### The refill that makes it work, and why it is free

The index maps are consumed by materialize (its node loop removes each key it reuses, the compose tail
drains and clears the rest) and rebuilt by `layout`. So between two composes in the SAME frame — which is
exactly the shape the app's frame loop produces, since it composes repeatedly until its notification
queue is quiet — the index starts EMPTY on the second pass. Without a fix, every container would find no
node and Enter: a full re-run of the tree on every frame where a notification arrived mid-compose.

`compose` therefore refills the index from the existing tree when it finds it empty. The refill costs
nothing extra: it calls the same `collect_node_keys` walk that materialize's own repair would have done
on those same frames, just earlier. `test_second_compose_in_a_frame_still_skips_unchanged_containers`
pins it — and it is worth recording that the first version of that test called `layout` between the two
composes, which refilled the index and hid the problem entirely (the test passed with the refill
disabled); the failing pass was the THIRD, not the second. Instrumenting the test is what showed the
real sequence: index 2 entries after the frame's layout → compose 2 skips (index still valid) → compose 3
would Enter on an empty index.

| frame-level, boxes 800 rows (best of eight) | before | after |
|---|---|---|
| **cold frame** | 4981 µs | **4594 µs** (-8%) |
| one row updated | 1201 µs | **1189 µs** |
| idle frame | 603 µs | 603 µs (flat — an idle frame never runs the Enter path) |

The idle column being flat is the expected shape, not a shortfall: this cost is only paid by containers
that Enter, and an idle frame enters nothing. A cold frame enters everything, which is why it moves.

Two tests came with it, and they cover different halves. `test_container_modifier_comparison_skips_
rebuilt_modifiers_and_enters_on_change` pins the comparison's SEMANTICS from the outside — a rebuilt
modifier with the same numbers still Skips (content does not re-run), a changed number still Enters — and
is written so that a version which only checked the Enter half would pass with the comparison removed
entirely. The second pins the refill.

### A fifteenth fix: the parameter buffer recycles instead of allocating per declaration

`changed()` pushed a fresh `Box::new(param.clone())` on every call — 8803 calls on a cold frame, one per
declared parameter per container per frame, and the slot's previous vector was dropped at the same time.
Now the two vectors EXCHANGE places: the slot hands its previous parameters back
(`SlotTable::replace_current_params`) and the next frame's declarations overwrite those boxes in place
(`ParamValue::set_from_any`). In a list — where every row declares the same parameter types — the same
handful of allocations circulates down the rows instead of one box per row.

The write cursor (`pending_next`) replaces `pending_params.len()` as "how many parameters this frame
declared": that vector now arrives carrying the previous frame's list, which may be longer or shorter, so
the Skip comparison reads `&pending_params[..pending_next]`.

| allocations per frame, 40-row list (test-visible counter) | before | after |
|---|---|---|
| first frame | 40 | 40 |
| second frame | 40 | **1** |
| third frame | 40 | **0** |

That counter exists because **no behavioural test can see this**: reusing a box and allocating a new one
produce identical state. `test_parameter_boxes_are_recycled_across_frames` asserts the shape above and was
verified to FAIL (40 allocations on frame 2) with the reuse disabled.

| frame-level, boxes 800 rows (best of eight) | before | after |
|---|---|---|
| one row updated | 1189 µs | **1142 µs** (-4%) |
| one row updated, 200 rows | 257 µs | **244 µs** |
| idle frame | 603 µs | 601 µs (flat — nothing declares params when nothing enters) |
| cold frame | 4594 µs | 4597 µs (unchanged — see below) |

#### The cold frame did NOT move, and that corrects the previous section

The thirteenth fix's split reported `changed()` at ~503 µs on a cold frame and listed it as a target. That
number is real, and this fix does **not** recover it — because of what a "cold frame" is in this bench: it
builds a FRESH `Composer` for every iteration, so there is no previous frame's buffer to recycle from and
every box is first-time storage. A composer that has run before recycles; one that has never run cannot.

So the honest accounting is: the cold frame's parameter boxes are the storage the slots need (one per
declaring group, ~3200 of them at 800 rows), not waste — no fix removes them. What was waste is the
*re-allocation every frame after that*, and that is what is gone: a steady-state frame declaring 800
parameters now allocates about one box instead of 800. The one-row-update column is the steady-state
measurement, and it is the one that moved.

(This is the third figure in this document corrected by asking what a scene actually MEASURES rather than
what its label says. The original layout table was wrong because an arm labelled "layout" ran a compose
inside its timed region; the thirteenth fix's own `entries` column had to be read before believing any of
its numbers; and this one is a scene whose "cold" means a brand-new composer every iteration. The pattern
is consistent enough to be worth stating plainly: **the label is a hypothesis, and the thing to check
first is what the code under the timer does.**)

### A sixteenth round: the content-closure split was measuring itself

This round was going to remove `Box::new(policy)` — the last per-container allocation the thirteenth fix's
split named (~135 µs on a cold frame, 42 ns/call). Instead it established that **most of that table is
instrumentation**, and that the target is not worth what removing it costs.

#### The split's own arithmetic refutes it

The thirteenth fix's buckets, all of them living INSIDE the content closure:

| bucket | µs/frame |
|---|---|
| `start_restartable_group` | 1441 |
| `changed()` | 503 |
| `Box::new(policy)` | 135 |
| `end_restartable_group` | 305 |
| `next_key()` | 212 |
| `end_node()` | 103 |
| **sum** | **2699** |

and the content closure it is a split OF, measured by a single timer pair around `content(ctx)`:
**1817 µs**. The parts exceed the whole by 48%. That cannot happen with real work, and the difference is
exactly the instrumentation: ~24 800 measurement points (3201 groups + 8803 `changed` + the rest) at
~35 ns per point — two `Instant::now()` calls plus two thread-local accumulations — is ~880 µs.

So the per-call column of that table is dominated by the probe, not by the framework, and **the buckets
cannot be added up**. What the split IS still good for is what it was actually used for: naming PLACES
that cost something (the hashers, the `Modifier` clone, the parameter boxes were all real, and each was
confirmed by the frame moving when its cause was removed). What it cannot do is size them.

That is a lesson worth stating plainly, because it is the same shape as the artifacts this document
already records: **an instrument that costs more than the thing it measures reports itself.**

#### What the honest sizes are

Two ways to get a size that is not the probe's, both used in the rounds that followed the split — and
neither of them is "read the bucket":

* **Remove the cause and watch the frame.** The `Modifier` clone: −8% on a cold frame when it stopped
  being copied. The parameter boxes: −4% on a one-row update when they stopped being allocated.
* **Measure the operation standalone.** This round did that for the one target left, because its
  reported size was the smallest and the doubt was largest:

| standalone, 100 000 iterations, best of 9 | ns/call |
|---|---|
| the probe's own enabled path, with the flag a compile-time constant | 0.3 — a CONTROL, not a measurement |
| `Box::new(BoxLayout::new())` + drop | **27.0** |

The first row is why the harness is only good for the second one: with the enable flag foldable, the
compiler deletes the timer entirely, so it cannot price the probe that way. The real per-point cost comes
from the arithmetic above (~880 µs ÷ ~24 800 points ≈ 35 ns), which needs no timer to be believed.

So the allocation is real: 3201 of them on a cold frame is ~86 µs, not 135. Real, and smaller.

#### Why `Box::new(policy)` was not taken

86 µs, and only on frames that Enter containers — an idle frame allocates none, and a one-row update
allocates one. Removing it needs one of two things, both worse than the prize:

* **Compose writes into the arena's policy pool.** The pool is `Vec<Box<dyn MeasurePolicy>>` with a free
  list that `materialize` allocates from; a slot would have to remember its index and overwrite the
  pooled box in place when the policy's concrete type is unchanged (which it is, every frame, for every
  component). This puts arena writes inside the compose phase — the separation the code documents
  deliberately, and the thing that currently makes compose's panic rollback tractable — and it needs its
  own rules for a type change, a slot that disappears, and a panic mid-compose.
* **Inline storage for small policies.** All the built-in policies are 4-24 bytes (`BoxLayout` is one
  enum, `ColumnLayout` four fields), so a small-buffer type would remove the allocation outright. That is
  hand-written unsafe code — or a new dependency, in a workspace that has kept its dependency list
  deliberately short — for 2% of a cold frame and nothing on a steady-state one.

Recorded rather than taken, with the numbers that justify the call. If a future round needs it, the
decision to make first is not "how do I remove the allocation" but "is compose allowed to write to the
arena", and the answer to that one belongs in `docs/architecture-audit.md`, not here.

### A seventeenth round: the verify walk's price was a bucket label

The target was "`materialize`'s verification walk, ~100 µs per frame". Both halves of that are wrong, and
the round is a measurement again rather than a fix.

**The ~100 µs was never the verification.** It came from the thirteenth fix's probe of
`collect_desc_tree`, which times the descriptor-tree walk AND the claim together. The verification's own
price had never been measured.

**Measured by removing it.** The claim walk's comparisons (the `prev_node_by_key` lookup per node and the
child-order comparison) were disabled in a bench build and the idle frame compared, six runs each way,
fastest of each:

| idle frame, boxes 800 rows | fast sample |
|---|---|
| with the claim's comparisons | 614 µs |
| comparisons disabled (the walk — and therefore the marks — still ran) | **597 µs** |

So the comparisons cost **~17 µs**, not ~100: the mark-and-traverse part is the rest, and it is not
separable — see below.

**The first attempt at that experiment was wrong in an instructive way.** It disabled the WHOLE walk
(returning "verified" immediately), not just the comparisons — and the bench panicked on its first idle
frame:

```text
[dup-key] slot_key 冲突：sk=0x0 节点 idx=5 … 覆盖了已有节点 idx=1
```

The walk has two jobs: it verifies, and it MARKS every node of the claimed subtree as reused. With the
marks missing, the compose tail frees those nodes — they are in `prev_node_by_key` and not marked — so
the live tree's own descendants get recycled under it, come back as `LayoutNode::default()` with
`slot_key == 0`, and the key walk finds two nodes claiming that key. **"Claim without walking" is not a
cheaper claim; it is a broken one**, and that is now written at the walk in the code rather than here
only, because the experiment that found it looked like a safe one-line change.

**And the premise I went looking for was refuted by the code.** The walk re-derives a structure the index
maps claim to describe, so the tempting simplification is "the maps ARE the arena — the walk is a
tautology". It is not: `app.rs` calls `poll_shared_flights()` AFTER `layout()`, and a flight detachment
unlinks nodes (`detach_source`'s `children.retain(...)`). That is a real window in which the arena moves
under a map that was built before it, and it is exactly what the child-order comparison covers —
`test_stale_arena_shape_makes_the_claim_bail` already exercises it deliberately.

| what this round established | value |
|---|---|
| the verification's real cost (comparisons only) | **~17 µs**, not ~100 |
| the walk's irreducible part (marks + traversal) | ~80 µs — required, see above |
| the window the comparisons guard | arena mutations after `layout` (flight detach) |
| the target | closed: mispriced by ~6x, and the remaining part is an invariant, not overhead |

### An eighteenth round: the layout cache map is deleted, not skipped

The last item on the list was layout's fused map walk (~220 µs per frame). The tenth attempt had tried to
keep both maps on a frame that changed nothing and was reverted; its own write-up pointed at the shape
that might work instead — **invalidate per node, not per frame**. This round got there, but by neither
route: it deleted half the walk.

**First, the price, by ablation.** `WINIA_LMAP_ABLATE` skipped one insert or the other at the walk
(a temporary env-gated switch, removed with the round), so each half was priced by removing it rather
than by timing it — and timing it would have been the sixteenth round's mistake over again, since the
walk visits 4000 nodes and an `Instant::now()` pair per node costs more than the thing being measured.
Idle layout, boxes 800 rows, three interleaved rounds each:

| `layout` only, idle | best of three |
|---|---|
| baseline | 411 µs |
| cache insert dropped (the `CachedNode` build still ran, black-boxed) | 210 µs |
| index insert dropped | 359 µs |
| both dropped | 167 µs |

So the cache map cost **~200 µs** and the index **~52 µs** — a 4x difference for two maps of the same
node count and the same hasher, which is the tell. The two inserts differ in what they write: a whole
per-node snapshot (`CachedNode`: text snapshot, sizes, constraints, registrar) against a `usize`. The
bill is that value's memory traffic, not hashing — and not the traversal either, which the third row
prices at ~167 µs *including the whole measure pass*. A cheaper hasher had already been tried on these
maps (the ninth fix); nothing about this cost was hash-shaped.

**Then, who reads it.** Counters at each of the cache's five reader sites, run across the library suite
(1070 tests), the bench, and the UI fixtures:

| reader | frequency |
|---|---|
| the Skip decision (`prev_nodes.contains_key`) | every Skip-eligible container, every frame |
| the text comparison on a reused node | **the live one** — 804 in the library suite, 794 in one typing session of the `text_field` fixture |
| the fallback restore in materialize (signature mismatch) | 1 in 7500 layouts, 0 elsewhere |
| the text comparison in that fallback | 1 in 7500 layouts |
| the restore for a fresh node on a Clean slot | **0 hits — never, in ~30 000 layouts** |

Two of those questions turn out to be the reuse index's question ("is there a node for this key"), one
needed a value the node itself already holds (`measured_size`, `flight_content_size`,
`cached_constraints` — read from the node the key named, which is fresher than the snapshot was), one is
the one field the node did not hold, and one was dead code that had never once found an entry.

**So the map was deleted:**

* `LayoutNode::last_text` — the snapshot the text comparison needs, on the node, written only when it
  differs, so a settled text node clones nothing (the old walk cloned the content `String` for every
  text node every frame, which is most of why the text scene moved more than the box scene).
* The comparison itself is now field-by-field against that snapshot (`text_content_matches`) instead of
  building a second snapshot and comparing tuples — the tuple form allocated to answer a question whose
  answer is "yes" almost every time.
* The Skip decision reads `prev_node_by_key`. A missing key already made `container_modifier_unchanged`
  fail, so the two conditions collapse into one lookup, and `compose` already repairs that index from the
  tree when it finds it empty (that repair was added for the same-frame second compose and is now also
  what makes the gate answerable before `layout` has ever run).
* The fallback restore reads the node at the index entry it just took. No node means no measurement to
  fold: the rebuild stays dirty and measures once, which is what that arm did on a cache miss anyway.
* The fresh-node restore site is gone. It was reachable only with an entry the cache had and the index
  did not, and it never fired; without it a Clean Entering node measures once and settles.

**One behaviour change came with it, and it is deliberate.** A compose with no `layout` before it (a
fresh composer's second frame, and several tests) used to Enter every container, because the cache the
Skip decision read was filled by `layout`. It Skips now — the index is repaired from the tree at the top
of `compose`. The tree is identical either way (the skip path re-attaches the container's children from
the index, which the updated test asserts); what changes is that the content does not run. `theme.rs`'s
note about that test shape was corrected rather than deleted, since the trap it warns about ("a test that
never Skips would make its own assertion vacuous") is still real, and its CONTROL still holds.

Both columns are this machine in this session: "before" is the profiled run that priced the two halves,
"after" is the best of the two runs made once the change was complete (the machine drifts ~15% between
runs; the `layout`-only rows are the steadiest, within 1% across runs, which is why they carry the
claim and the frame rows are for scale).

| boxes 800 rows | before | after |
|---|---|---|
| idle frame | 828 µs | **546 µs** |
| one row updated | 1521 µs | **1123 µs** |
| cold frame | 5839 µs | **4732 µs** |
| `layout` alone, idle | 227 µs | **154 µs** |
| compose(unclean) + layout, nothing changed | 627 µs | **548 µs** |
| layout, every size re-measured | 1020 µs | 948 µs |

| text 800 rows | before | after |
|---|---|---|
| idle frame | 1728 µs | **715 µs** |
| one row updated | 2366 µs | **1297 µs** |
| cold frame | 29162 µs | **24460 µs** |
| `layout` alone, idle | 1137 µs | **181 µs** |
| frame (compose + layout), one row updated | 2465 µs | **1350 µs** |

The text scene is where the deletion shows: its `layout` alone falls 6x, because it was paying a
`String` clone per text node per frame to build a map that only ever had to answer one comparison. The
"every size re-measured" row barely moves, which is the control — that scenario spends its time in
measure, not in the walk.

**Verified:** library suite 1071 (including a new unit test for the compare/refresh pair, whose sharp
edge is that a field dropped from the hand-written comparison is invisible everywhere else), UI suite
47/47, plus every other test target in the package.

### A nineteenth round: the prune's buffers are 0.6 µs, and the note that priced them was wrong

This round produced no code. It priced the entry above it, and the entry was wrong about where the
function's time goes — which is the third time in four rounds that a target's label did not survive
being measured (the claim walk's ~100 µs was a bucket label; the "6 µs Skip decision" was a residue
artifact), so it is worth stating what was actually measured.

Phase timers inside `prune_stale_child_links`, accumulated per call and printed every 500th, compose-only
at 800 rows (3201 arena nodes — the row tree's real count, not the 800 the scene is named for):

| phase | per call |
|---|---|
| `reachable = vec![false; len]` + the stack's first allocation | **0.2 µs** |
| the reachability DFS (pop, mark, push children) | **10.4 µs** |
| `dup_stamp = vec![0; len]` (25 KB, zeroed) | **0.4 µs** |
| the per-parent loop (unreachable clear + duplicate check) | **5.5 µs** |
| **total** | **16.5 µs** — which is the ~16 µs the eighth fix left and this document kept quoting |

Three `Instant::now()` pairs per frame are ~60 ns against the 16 500 ns being measured, i.e. the
instrumentation is 0.4% of the item and cannot manufacture a 0.6 µs reading; the phase that is small is
small and the phases that are large are large.

**So the buffers are 0.6 µs of 16.5, not ~1% of a frame (~5 µs at today's numbers), and the traversal is
the rest.** Both traversals are cheap per node — 3.2 ns for the DFS, 1.7 ns for the strided parent loop —
which is what a pointer chase over a 3201-node arena costs when the node struct is ~500 bytes: the DFS
follows `children` into a second allocation per node and the loop strides the whole node array reading
one `Vec` header per node. Neither is a layout accident; the only way to remove them is to not visit
every node, and that is the round-10 shape — a whole-frame invariant that nothing maintains.

The eighth fix had already measured that invariant's premise FALSE on this exact function: a frame with
**4** groups entered really does repair a stale listing (`AnimatedVisibility` retiring its subtree), so
"skip it when nothing entered" would have passed the suite and broken one group deeper. Two traversals
whose failure mode is a `[dup-key]` panic or a ghost that paints nothing are not worth 16 µs of a 546 µs
idle frame — 2.9%, now a measured number rather than an estimate.

**The next real item is the row loop** (~415 µs, the largest bucket left on the compose side by an order
of magnitude), and it is next because it is the only one that is paid on the frame shape an application
actually has — one row changed → the container re-runs its 800 iterations. The 16 µs here is paid on
every frame equally, which is why closing it is the right call rather than chasing it.

### A twentieth round: inside the row loop, and one map that was still on the std hasher

The row loop is the last big bucket: 800 rows re-run because the container's own state moved, every row
declaring a parameter that did not change, so every row Skips. Measured as `container dirty` minus
`idle`: **~450 µs** of the compose, ~560 ns per iteration.

**It is not one hot spot, it is about ten small ones.** That is the round's main finding, and getting it
took two instruments because the obvious one does not work here:

* a **sampled** per-function probe (every 32nd call, guard-start/guard-drop) — per-call clock pairs would
  cost more than the item, six of them per row on a 500 ns row being the sixteenth round's mistake in a
  new place. Even sampled, the numbers carry the Windows `Instant` floor (~20-40 ns per pair), so they
  are upper bounds: `next_group_key` ~45-97 ns, `changed` ~59 ns, `start_restartable_group` ~76 ns (of
  which `start_slot` ~35, the Skip tail ~38), `end_restartable_group` ~42 ns (of which `end_node` ~37).
  Two lessons came out of building it: a guard left alive to the end of the function measures everything
  after it (the first version reported a `stable-base` window containing the two windows after it), and
  two guards sampling on the same counter land on the same call, so each window contains the other's
  overhead — the sampling is staggered by slot now.
* **ablations** (floor-free), each chosen so the control scene produces the same tree with the step
  disabled: `params_equal` ≈ **28 ns/row** (~22 µs/frame), `container_modifier_unchanged` < 12 ns/row,
  the Skip tail's three writes < 15 ns/row, and a `dirty_keys.is_empty()` short-circuit in `start_slot`
  — which the counts suggested should pay (1784 `start_slot` calls a frame) — measured **no win at all**
  and was dropped: an empty `hashbrown` map has no table to probe, so the removal it guards is ~2 ns.

Two ablations also failed loudly rather than measuring what they were aimed at, which is worth keeping:
disabling the parameter commit turned the loop into 800 Entering groups (the `entered` column said so),
and disabling the GROUP_STACK push/pop did the same — for a function whose whole job is decide-Skip,
"did the scene change shape" is the check that makes a fast number believable.

**The win was in a shared structure's hasher.** The convergence pass after compose looks up
`compose_slot_reads` up to three times per ENTERING group — 800 groups in this loop is ~2400 lookups a
frame — and both that map and the local `reads_by_slot` were still `HashMap<u64, _>` with the std hasher
on keys the composer had already mixed. That is the ninth fix's rule, never applied to these two because
they are per-frame maps rather than per-node ones; in a list they are per-node-shaped. `SlotKeyMap` on
both (and on `layout_slot_reads`, which the layout half of the same pass walks):

| compose only, boxes 800 rows, container dirty (every row skips) | value |
|---|---|
| before (HEAD, best of three interleaved blocks) | 871-939 µs |
| after (`SlotKeyMap`), same blocks | **814-913 µs** |
| per-block difference | **24, 57 and 44 µs** — the same direction in all three |
| control: compose idle, where the ENTERED set is small | no measurable change (438-442 vs 444-458) |

The control is the evidence that the win is where it is claimed: this pass's cost is proportional to the
number of groups that RAN, so a frame where only the container ran should not care — and does not. The
measurement had to be blocked (both runs of one binary, then both of the other) because the machine
drifts more between blocks than the effect is large: an earlier interleaved-by-pair version of the same
comparison read 4/4 for the new binary, then 2/2 the other way on a re-run, which is what a
pair-alternating design does when the first run of a pair is systematically different. Blocking removed
the ambiguity; the doc's standing rule (best sample, and never compare across runs taken minutes apart)
is what turned the first result into an artifact and the second into a measurement.

**Not taken, with the reason:** the pass still walks every ENTERED key, and a reader-driven shape (iterate
the groups that READ, which is what actually changes, and test the few entries in `compose_slot_reads`
against the entered set) would remove the remaining ~3 hash lookups per entered group — worth ~2% of this
frame, in exchange for a semantic change in how the dependency graph converges whose failure mode is a
frozen animation or a missed update. That is the same trade this document refused on `collect_live_keys`
(a behaviour change in scope pruning) and on the params double-compare below. The hasher swap got 5%
without touching semantics; the restructure can wait for a reason.

**Also found, also not taken: the same parameter comparison runs twice per declaring group per frame.**
`ComposeCtx::changed` compares the incoming value against the candidate child slot (and returns the
answer), then `start_restartable_group` runs `params_equal` over the pending buffer against the slot
`start_slot` landed on — the same values, compared again, ~28 ns. Collapsing it needs the verdict to be
carried across the two calls *and* gated on "start_slot reused the slot `changed` looked at", because in
the structural-change branch the two questions have different answers (the new slot has no parameters, so
the group must Enter). A coupling across three functions in the key/parameter machinery, with stale
content as the failure mode, for ~2% of one frame shape: refused, recorded here so the next attempt
starts from the numbers.

## What the frame's O(tree) floor is made of (instrumented)

With the per-call profiler, per frame, boxes 800 rows. The two columns are the same tree in the two
states that matter: every group Skipped, and one row's state moved. The compose column is after the
eighth fix, the layout column after the fifth (the layout side is untouched by the sixth through
eighth). These buckets are instrumented figures, so they are immune to the load that makes one
frame-level run differ from another — they are the better evidence for what a change did, with the
frame-level tables as the sanity check.

| bucket | idle (0 entered) | one row updated |
|---|---|---|
| `materialize` (now: verify-and-claim walk) | ~100 µs | ~100 µs |
| `prune_stale_child_links` (arena walk, after the eighth fix) | ~16 µs | ~16 µs |
| `collect_live_keys` (after the eleventh and twelfth fixes) | ~35 µs | ~35 µs |
| `register_modifier_deps` (arena walk) | ~30 µs | ~31 µs |
| compose setup (snapshots, resets, pending drain) | ~70 µs | ~80 µs |
| reconcile (after the third fix) | ~2 µs | ~45-68 µs (the twentieth round's hasher cut 24-57 µs of it) |
| the row loop (800 reads + 800 Skip decisions) | — | ~450 µs |
| **compose total** | **~420 µs** | **~832 µs** |

Those totals are the frame-level `compose only` arms (best of eight) rather than a sum of the buckets
above, which are instrumented and were taken in different rounds; the row-loop figure is the control
scene's difference (`container dirty` minus `idle`). An earlier version of this table read ~300 / ~840
and was stale by three rounds.

The cold frame's split is different from both columns above, because everything in it runs. The
thirteenth fix measured it as: content 1817 µs (of which `start_restartable_group` 1441, `changed` 503,
`end_restartable_group` 305, `next_key` 212, `end_node` 103, and `Box::new(policy)` 135 outside), plus
materialize 1333 (node loop 678, claim walk 279), tail 343, live keys 69, prune 67 — compose 3321 µs;
layout 1152 (measure 675, the map walk 254, transaction 35, rest 128). The fourteenth fix removed the
`prev_modifier` clone from `start_restartable_group` (measured 297 µs of that 1441).

| layout, same tree | idle, before the fourth fix | idle, after the ninth |
|---|---|---|
| `LayoutTransaction::new` | ~170 µs (149 of it the map clone) | ~15 µs |
| `measure` | **~0.01-0.04 µs** — every node folds, nothing re-measures | same |
| the fused map walk (`collect_layout_maps`, today's `collect_layout_index` — its cache half was deleted in the eighteenth round) | ~940 µs as two walks | **~220 µs** |
| the rest (dirty marks, deps, cleanup) | ~120 µs | ~90 µs |
| **layout total** | **~1230 µs** | **~325 µs** measured on this arm (222 µs in the frame arm) |

What is left of an idle frame is bookkeeping *about* the tree rather than work on it, on both sides:
`prune_stale_child_links` walks the whole arena as a defensive repair, `collect_live_keys` walks the
slot tree, `materialize`'s verification walk visits both trees, and layout's walk rebuilds the reuse
index (since the eighteenth round the only whole-tree map there is). None of it does anything with the rows that did not change — they are the next round's targets,
and they are listed below. Note that the row loop's own cost reads larger than the loop's instrumented
parts: it is measured against the compose-only idle figure, which came down several times while the
loop itself did not change, and since the twentieth round we know the parts sum to about half of it
(the rest being the row closure's own call and the benchmark's per-row bookkeeping).

### Read placement still does not matter

`row_scoped` (the row reads its own state handle, so the row's scope is the dependent) against `row`
(the list reads and passes the value down). At 800 rows: idle 1589 vs 1572, one row updated 2351 vs
2383 — **no difference beyond noise**. Now that reads are cheap the conclusion is stronger than it was:
the frame is the walk, not the reads, so a list does not need to be contorted for read placement. (The
two shapes are otherwise identical; the first version of this scene built less content in the scoped
row and appeared to win, which is the kind of comparison error this document is annotated to avoid.)

## The layout half (and one artifact of a mislabelled arm)

An earlier version of this document said "the layout figure is pathological: one row's update costs 4x
more than re-measuring the whole tree". **That was a measurement artifact of my own making**, and it is
worth recording because it is easy to repeat: the arm labelled "layout, one row updated" ran
`compose_only()` inside the timed closure, so a compose cost was being read as a layout cost. The
benchmark's labels now say exactly what each arm times.

With the arms separated (boxes, 800 rows, before the subscription fix):

| arm | fast sample |
|---|---|
| compose only, nothing changed | ~1200 µs |
| compose only, one row updated | 6250 µs |
| layout only, nothing composed | 700 µs |
| layout only, every size re-measured | 1495 µs |
| frame (compose + layout), one row updated | 7980 µs |

Frame minus compose put the layout of a one-row update at ~1730 µs — between an idle layout (700) and a
full re-measure (1495), so **layout was never the problem**: it re-measures nothing when nothing
changed size, and its walk is the tree, not the update. Those two figures have since come down to 460
and 1162 µs (the fourth fix, above) — the larger one by re-measuring *better*, not by re-measuring less.

The old flat-in-position and flat-in-count evidence still explains the *shape* of that cost, correctly,
even though the number derived from it was wrong:

| compose, boxes 800 rows | then | now | groups entered |
|---|---|---|---|
| row 0 dirty | 6438 µs | 1580 µs | 1 |
| row 400 dirty | 6310 µs | 1575 µs | 1 |
| row 799 dirty | 6277 µs | 1614 µs | 1 |
| 2 adjacent rows dirty | 6744 µs | 1558 µs | 2 |
| 10 adjacent rows dirty | 6707 µs | 1518 µs | 10 |

Flat in WHERE the dirty row is and flat in HOW MANY rows are dirty, then and now: neither the change
nor its position is the cost, because the container's closure re-runs either way and the loop it
contains is the frame.

## Collections: `StateList` vs `State<Vec>`

The read is where the type pays for itself. A `State<Vec<T>>` read hands back a full clone of the
vector — every element copied — and a reader does that every time it renders. A `StateList` read is one
`Arc` clone.

| items | `State<Vec>` read | `StateList` read | ratio |
|---|---|---|---|
| 100 | 0.047 | 0.011 | 4x |
| 1 000 | 0.100 | 0.011 | 9x |
| 10 000 | **1.884** | **0.013** | **145x** |

`StateList`'s read is flat (it is O(1) in the collection) where `State<Vec>`'s grows linearly. For a
list rendered every frame, that is the difference.

Mutation is the smaller half, and honestly so: **both copy the contents** — `State` owns its value, and
the list publishes a new snapshot — so what differs is `State::set`'s whole-collection comparison and
one clone.

| items | `State<Vec>` push | `StateList` push | ratio |
|---|---|---|---|
| 100 | 1.381 | 0.846 | 1.6x |
| 1 000 | 2.099 | 1.336 | 1.6x |
| 10 000 | 7.201 | 4.658 | 1.5x |

## Three artifacts this benchmark hit, and what they cost

Each is in the file as a comment where it bit, because each looked like a framework problem and was
not:

1. **A counter read without resetting** reported the first frame's count forever, so an idle frame
   read "every row entering" and a one-row update read 750 of 200 rows. `frame_counted` now reads and
   resets.
2. **`#[composable]` does not declare a function's parameters.** Removing the explicit
   `ctx.changed(&value)` (because the macro has one, surely?) made every row Skip forever — reported
   as "one row updated: 0.00 entered". The framework's own components call `ctx.changed` themselves.
3. **Not composing inside `app_root!`** panics: `next_key` requires a stable key source, and the root
   of a composition has none until the macro supplies it. The bench now composes the way an
   application does.

The variance lesson is above: absolute figures from one run are not comparable with another run on a
loaded machine, so the fast sample is the headline and the median is shown for scale.

## Open optimization targets (measured, not attempted)

- **`materialize`'s claim walk — PRICED AND CLOSED (seventeenth round).** The "~100 µs" was a bucket
  label (`collect_desc_tree`, which times the descriptor tree and the claim together), not a measurement
  of the verification: the comparisons cost **~17 µs** (idle frame 614 → 597 with them disabled, best of
  six each way). The rest of the walk is the marking, and that cannot be dropped — a variant that
  skipped the walk corrupted the tree to `[dup-key]` on the first idle frame. A structure fingerprint
  would replace the ~17 µs, not the ~80, so the design it would need (a maintained per-slot digest,
  cross-checked in debug) is not worth its price. See that round's section.
- **`prune_stale_child_links`'s remaining ~16 µs — PRICED AND CLOSED (nineteenth round), and the
  proposal in this entry was wrong.** It said the remainder was "the reachability walk plus two buffer
  allocations per frame", and that reusing the buffers "buys ~1% of the frame". Phase timers inside the
  function, at 800 rows (3201 nodes, the row tree's real node count): allocation **0.2 µs**, reachability
  DFS **10.4 µs**, stamp-vector allocation **0.4 µs**, per-parent loop **5.5 µs** — so the buffers are
  **0.6 µs**, four percent of the function and 0.1% of a frame, and reusing them needs a home for three
  buffers plus a persistent stamp counter. The two traversals are the function, at ~3.2 and ~1.7 ns per
  node, which is where a pointer chase over a 3201-node arena lands: the only way to move it is to stop
  walking the whole arena, and that is the round-10 class of change (its premise was measured false on
  this very function in the eighth fix, where a frame with 4 groups entered really did repair a stale
  listing). Closed.
- **`collect_live_keys`'s remaining ~35 µs** (after the eleventh and twelfth fixes): the inserts dominate,
  and they are cache misses into a table rather than hashing, so no cheaper hasher helps from here. The
  only way further is to not build the set — see the eleventh fix's section: the shape that would make it
  replaceable ("record the keys that leave the tree") is refuted by a test, because scopes leave residue
  behind. A solution in that direction would have to make scopes prune (or record the residue when it is
  created), which is a behaviour change with its own suite to satisfy, not an optimization.
- **Layout's fused map walk — CLOSED (eighteenth round), and not by skipping it.** The tenth attempt
  tried to keep both maps on an untouched frame and was reverted (a global "did anything change" is not
  a property this codebase tracks; see its section below). The eighteenth measured the walk by ablation
  first — the cache half `slot_key → CachedNode` cost **~200 µs** of an idle 800-row layout against
  **~52 µs** for the reuse index, both being value memory traffic rather than hashing — and then counted
  the cache's readers across the library suite, the bench and the UI fixtures. Three of the four reader
  sites were cold or dead, the hot one was the text comparison, and the Skip decision read the map only
  to ask "is there a node for this key". So the map was not kept, it was **deleted**: the text snapshot
  moved onto the node (`LayoutNode::last_text`), the readers that needed an arena node read it, and the
  one that had no node to read measured instead. The walk now fills the index only. Idle frame at 800
  rows 828 → 546 µs (boxes) and 1728 → 715 µs (text, where the `String` clone per text node per frame
  was most of the bill); `layout` alone 227 → 154 µs and 1137 → 181 µs. See that round's section.
- **The row loop's ~450 µs — ATTRIBUTED (twentieth round), and 5% of it fixed.** 800 iterations at
  ~560 ns, and the round's finding is that **there is no hot spot to remove**: it is ~10 pieces of 20-100
  ns, each individually justified (the key lookup, the parameter compare and write, two slot
  navigations per row — the `#[composable]` fn scope plus the restartable group — the Skip tail, the
  dependency convergence). Sampled per-function timings and floor-free ablations are in that round's
  section; the two ablatable items are `params_equal` at ~28 ns/row and `container_modifier_unchanged`
  below 12 ns. What did come out of it: `compose_slot_reads`, `layout_slot_reads` and the convergence
  pass's local read map were still on the std hasher — 2400 lookups a frame on pre-mixed keys — and
  moving them to `SlotKeyMap` cut **24-57 µs** (blocked A/B, and no change on the idle control, which is
  where the pass is nearly empty). Still open, with their designs and refusal reasons recorded: the
  reader-driven convergence pass (~2%) and the doubly-run parameter comparison (~2%).
- **`Box::new(policy)`, ~86 µs on a cold frame — MEASURED AND NOT TAKEN.** The thirteenth fix's table
  said 135 µs; the sixteenth round measured the operation standalone at 27 ns/call (3201 containers =
  ~86 µs) and established that the difference was the probe. It is paid only by frames that Enter
  containers — an idle frame allocates none, a one-row update one — and removing it needs either compose
  writing into the arena's policy pool (breaking the separation that makes compose's rollback tractable,
  with new rules for a policy type change, a vanished slot and a mid-compose panic) or hand-written
  inline storage for small policies (all the built-ins are 4-24 bytes) in a dependency-light workspace.
  The sixteenth round's section has both designs and the numbers behind the call.
- **A cold frame's parameter boxes are not recoverable** — they are the storage the slots keep, one per
  declaring group, and the fifteenth fix's section explains why a fresh composer has nothing to recycle.
  Anything that removes them has to remove the per-group parameter storage itself, which is a different
  design (the whole `changed`/`params_equal` skip mechanism).

None of these is claimed as a bug: they are the cost of the current design, now visible and comparable,
and each is one round of work with this bench as the measuring stick. The twelve defects that *were* bugs
— a read that was O(tracked signals), a layout snapshot that cloned fields layout cannot write, a reverse
graph rebuilt when its forward graph had not moved, a layout snapshot that deep-copied two maps it was
about to rebuild, a frame cache that carried a whole `Modifier` per node for one text comparison, two
per-node hash lookups in `materialize`'s claim path, ~1600 per-frame allocations in the prune to check
lists that are almost always already correct, a SipHash on 8000 pre-mixed keys per frame, two
`Vec::reserve` calls sized from a field nothing maintains (so they asked for two elements), a SipHash on
the per-node path counters, a `Modifier` clone per Entering container kept only so the next frame could
compare against it, and a `Box` per declared parameter per frame that a slot's previous vector could
have stored — were all found by measuring one bucket and finding something else inside it. The seventh fix is a different shape of change (a design that removes work
rather than a defect), and it produced its own two bugs on the way: both of them cases where the rest of
the frame was treating "the index is empty" as a proxy for something else. The eighth is the one round
whose planned approach measured FALSE before it was written (see its section), which is worth knowing:
the plan was on the list for two rounds and one probe retired it in an afternoon. The tenth went the
other way — written, measured green on the library suite, then reverted when the UI suite found the
fourth subsystem the cache depends on — and that one is written up for whoever tries it next. The
eleventh produced a measurement artifact of its own (a residue count taken after the frame, when the
markers that identify a skipped subtree have already been consumed) and then the shape that answered the
question it was asked, which is why the invariant it pins down now has a test instead of a comment. The
fourteenth nearly shipped a test that could not fail: it called `layout` between the two composes it was
comparing, which refilled the very index the test was written to check, so it passed with the fix
disabled — instrumenting the test instead of reasoning about it is what showed the real sequence
(compose 2 skips on the index the frame's layout left; compose 3 is the one that would have re-entered
everything). The sixteenth changed no code at all: it caught the thirteenth round's own split reporting
its instrumentation (parts summing to 2699 µs inside a 1817 µs container), priced the one target left
standalone, and closed it as not worth its design cost — which is a result too, and the one this
document's method is for. The seventeenth did the same for the last "measured" target on the compose
side: the figure was a bucket label rather than a measurement of the thing it named, the real price is
~6x smaller, and the part that remained turned out to be an invariant — disabling it to measure it
panicked with `[dup-key]` on the first idle frame, which is how the walk's second job (marking the
subtree as reused) came to be documented in the code instead of being rediscovered.

## What a measure-time subcomposition costs a frame

`cargo bench -p winia -- subcompose` runs one added scene (`Kind::SubBox`): the SAME row shape as
`boxes`, with a `BoxWithConstraints` (content: a short `Text`) as each row's first child. The two tables
differ by exactly that, so the difference is the subcomposition's price. 800 rows:

| scene (800 rows) | `boxes` — no subcomposition | one `BoxWithConstraints` per row |
|---|---|---|
| cold frame | 5332 | 12448 |
| **idle frame** | **621** | **63233** |
| one row updated | 1247 | 61767 |
| layout, idle (no compose) | 174 | 176 |

**~78 µs per subcomposing node per frame** on an idle frame: `(63233 − 621) / 800`. An idle compose
re-composes every subcomposition, while pure layout of the same tree is free (176 µs — unchanged from
the `boxes` tree of that size).

Where it came from, measured rather than inferred, in the code as it stood then: two rules kept such a
node from folding. `materialize` marked a subcomposing node dirty each time it was materialized, and
`measure_node` refused to fold a node carrying `subcomposed`, so every frame's measurement re-ran the
policy, which re-composed the content and re-adopted it. It was NOT the compose-end seeding that also put
those nodes into `layout_dirty_keys`: disabling that seeding took the idle frame from 63233 to
**60389 µs** (−4.5 %). Both rules are gone (see the fix below); the figures in this paragraph are the
"before" column of the table further down.

What followed from the number: the facility pays about two orders of magnitude over a plain container
per frame when nothing is done about it, so it belongs where a screen has FEW subcompositions — a
`BoxWithConstraints` per section, a `TabRow` indicator — and not in a list where every row carries one.
The rest of this section is what that bought back: first idle frames, then the one-row frame.

One more figure from the same round: the `children` filter a policy now receives (the adopted
subcomposition child is excluded, which is what makes `TabRow`'s `tab_count` right) costs nothing even
on this 800-subcomposition tree — idle 63233 with it, 63830 without it.

**The fix, in two halves (2026-09-27).** The discriminator is now in place: a
subcomposing node folds like any other when its composition did not change (`materialize` no longer
force-marks it dirty; `measure_node`'s two fold checks no longer special-case `subcomposed`), and the
compose-end seeding carries the `dirty` guard it needs (`dirty && declares`). Neither half works alone —
the guard turned the acceptance test red when it was tried without the fold — and together they move the
idle frame by two orders of magnitude:

| scene (800 rows) | before | after |
|---|---|---|
| idle frame | 63233 | **1045–1089** (−98 %, ≈60x) |
| cold frame | 12448 | 14555 |
| one row updated | 61767 | 62076–65707 |

A counter run explains the idle row and narrows the other one. Temporarily instrumented (removed again):
an **idle** frame runs **0** subcompositions and, on the one-row frame, **2** nodes are seeded and **2**
come out of `materialize` dirty — while **800** subcompositions still run. So the remaining cost is not
the seeding and not materialize; the other ~798 nodes re-measure for a reason neither of those set, and
the next instrument has to separate the OUTER tree from the inner composers' trees while counting (an
earlier version of this count did not, and reported "2401 subcomposing nodes measured" when that number
was mostly the inner trees' own nodes — 800 subcompositions × ~3 nodes each).

A counter run explains the idle row and narrows the other one. Temporarily instrumented (removed again):
an **idle** frame runs **0** subcompositions and, on the one-row frame, **2** nodes are seeded and **2**
come out of `materialize` dirty — while **800** subcompositions still run. So the remaining cost is not
the seeding and not materialize; the other ~798 nodes re-measure for a reason neither of those set, and
the next instrument has to separate the OUTER tree from the inner composers' trees while counting (an
earlier version of this count did not, and reported "2401 subcomposing nodes measured" when that number
was mostly the inner trees' own nodes — 800 subcompositions × ~3 nodes each).

**And here is where it went (2026-09-28): two defects, both in the invalidation path, plus a third that
the first two were hiding.** The counter the paragraph above asks for did separate the two trees (the
layout nesting depth: depth 1 is the outer tree, a subcomposition's own `layout()` runs at depth 2), and
the one-row frame answers as follows: **2 keys hit, 4001 nodes marked `layout_dirty`, 800 subcompositions
run, 3201 outer nodes re-measured.**

1. **`subcomposed` was not a per-node fact.** `measure_node` set it by comparing a "subcompositions parked
   so far" counter before and after a measurement, so it was also true for every ANCESTOR of a
   subcomposing node. The compose-end seeding asks `dirty && (policy.subcomposes() || subcomposed)`, so
   the frame's root was seeded on every frame that changed anything — the seeded key list for a one-row
   frame was `[root, updated row]`. The flag is now recorded by `Composer::park_subcomposition` on the
   node that actually parked, and is never inferred from a count.
2. **`apply_layout_dirty` marked the hit node's whole SUBTREE,** not just its ancestors: the walk passed
   `hit || ancestor_dirty` down to the children, so a hit on the root marked all 4001 nodes. Its own doc
   comment said "hit node + ancestor chain". Marking the subtree is redundant — a hit node re-measures
   and that re-measure reaches children through the ordinary fold check. The walk now marks the hit and
   its ancestors only.
3. **Fixing 1 and 2 exposed the real gap they had been masking:** a node whose own `MODIFIER` changed does
   not re-measure when its slot stayed Clean. A container or leaf built by `start_node` has no parameter
   list of its own — its modifier IS its parameter list — and a value computed from a state read in a
   PARENT's scope (`max_width(cap.get())`) dirties the parent's slot, not this node's. Before, the
   ancestor seeding plus the subtree cascade re-measured such a node by accident; with 1 and 2 fixed, the
   `bwc` UI fixture's click stopped reaching its `BoxWithConstraints` content (its text kept the old
   cap) and the test timed out on a click that HAD landed. Compose compares the modifier chain for the
   same reason; `Composer::node_modifier_changed` now does too, and the descriptor's `dirty` is
   `slot_status != Clean || node_modifier_changed(..)`. A `BoxWithConstraints` unit test pins it
   (`layout::box_with_constraints::tests::a_cap_change_in_the_composition_reaches_the_content_the_box_composes`),
   and it is the only one of the three fixes with a measurable cost on the scenes that do not subcompose
   at all — one `param_eq` per node whose creator ran (a skipped subtree never reaches `start_node`, so
   an idle frame pays nothing). `boxes` at 800 rows: idle 558 µs, one row updated 1063 µs, against 621 /
   1247 before it.

| scene (800 rows) | before any fix | two fixes | all three |
|---|---|---|---|
| idle frame | 63233 | 1045–1089 | **1038** |
| cold frame | 12448 | 14555 | 14984 |
| one row updated | 61767 | 62076–65707 | **1696** |
| frame (compose+layout), one row updated | — | 146770 | **1528** |
| compose, one row updated | — | — | 1351 |
| layout, idle (no compose) | 176 | — | 183 |

The one-row frame is the headline: **61767 µs → 1696 µs (−97 %, ≈36x)**, and it is now the same order as
the `boxes` scene's one-row frame (1063 µs) plus the one row's actual subcomposition. The two defects
were invisible to every previous measurement because a one-row update is the only shape that shows them
together: it needs a hit whose subtree is the whole tree (1 seeds the root), and a seeding whose effect
only shows when the hit's descendants are marked (2 is what marks them).

Each half is verified by reverting it behind an env-gated switch, one at a time: restoring either one
alone does NOT bring the old cost back (`one row updated` measured 1571 µs with the old flag and the new
marking, ~1700 µs with the new flag and the old marking), and restoring BOTH brings the 87788 µs row
back. For the `bwc` UI fixture it is the mirror image: it passes only with both old behaviors, which is
what makes it a case that had been relying on the accident — with the modifier fix in place it passes on
the fixed tree too.

### What the branch costs the scenes that PREDATE it (the drop-it-or-keep-it question)

Every change on this branch (the fold rule for a subcomposing node, the compose-end seeding, the
`apply_layout_dirty` walk, `node_modifier_changed`) sits in the SHARED invalidation path, so the scenes
that existed before the branch are the ones that would show a regression. They do not:

| scene (800 rows) | v2, from the rounds recorded above | this branch |
|---|---|---|
| `boxes`, idle frame | 546–621 | 559 |
| `boxes`, one row updated | 1142–1247 | **1084** |
| `boxes`, cold frame | 4732–5332 | 4844 |
| `text`, idle frame | 715 | 749 |
| `text`, one row updated | 1297 | 1332 |
| `text`, cold frame | 24460 | 26445 |
| `text`, frame (compose+layout), one row updated | 1350 | 1350 |
| `boxes`, `layout` alone, idle | 154 | 160 |
| `text`, `layout` alone, idle | 181 | 179 |

Every row is inside the ~15 % run-to-run drift this document warns about at the top of its rounds, and
the two arms that drifted least across those rounds (the `layout`-alone pair) are equal. The pre-branch
column is v2's own last recorded state (`8e7dd7c` + its two docs commits; v2 differs from the branch
point in nothing but those two files), the branch column is `cargo bench -p winia` on `804eae0`, fastest
of 9 samples.

So the branch costs the scenes it inherited **nothing measurable**. What it costs is the NEW scene: the
same 800-row tree with one measure-time subcomposition per row runs an idle frame in 1040 µs (against
559 for `boxes`) and a one-row frame in 1554 µs (against 1084), i.e. **≈0.6 µs per subcomposing node per
idle frame** — and that is the price of a feature that did not exist before this branch
(`BoxWithConstraints` composing its content with the constraints measurement just computed, and
`TabRow`'s caller-supplied indicator slot). A screen that uses neither pays nothing.

## Independent label restart

`cargo bench -p winia -- independent` runs a synthetic scene with 800 rows whose state is read by
labels built with `ctx.independent_label`. The last arm forces a full pass after each write. That
control changes the work performed; it is not an ordinary fallback or an isolated scheduling cost.
These timings include the write, recomposition, layout, and benchmark bookkeeping, but no drawing or
GPU submission. The cold arm also includes constructing and dropping a fresh tree.

| Arm | Median batch-average time | Label readers per frame |
| --- | ---: | ---: |
| Cold tree construction, frame and drop | 74 501 µs | 800 |
| Idle recompose and layout | 44 µs | 0 |
| One row updated, label restart | 933 µs | 1 |
| One row updated, forced full pass | 66 649 µs | 800 |

The original report mislabeled the reader counter as “groups entered”. Only a separate single-frame
check recorded zero root executions and one label reader after a write, and zero of each on an idle
frame; the forced arm did not separately count root or row executions. The two batch medians differ by
about 71 times for this particular forced control; this does not isolate either composition or layout.

Neither the reader time nor the shares spent in layout preparation, actual measurement, placement, or
other work were measured by that run. In particular, the figures do not establish that all siblings
were remeasured or that 99% of the fast-path time was layout.

Context for the size of the full-pass figure: this row is a `Text` plus a small `Column` holding another
`Text`, and the whole tree is 800 of them, so 66.6 ms is a deliberately heavy screen, not an ordinary one.
An earlier measurement elsewhere in this document puts a real `lazy_column_demo` frame at 1649 µs; its
different scene and measurement method make it context, not a matched comparison.

These runs used skia-safe 0.159.0 and wgpu 31. The benchmark profile has `debug_assertions = false`,
so debug-only runtime tracing is disabled.

### Per-frame independent-label phases

Run `cargo bench --locked -p winia --features bench-internals --bench recompose -- independent-phases`.
The scene updates one of 800 rows. Each run alternates the two arms, with 100 warmup frames and 400
measured frames per arm. State writes, forced invalidation, and reading the counters are outside the
timers. Root, row and label counter increments and cloning row handles are inside. Neither arm draws
or submits GPU work.

| Arm | Recompose API p50 / p95 | Layout API p50 / p95 | Combined p50 / p95 | Root / row / label calls per frame |
| --- | ---: | ---: | ---: | ---: |
| Label restart | 153.5–158.0 / 217.9–227.0 µs | 1,003.8–1,069.5 / 1,595.1–1,753.0 µs | 1,160.3–1,234.5 / 1,828.0–1,954.3 µs | 0 / 0 / 1 |
| Forced full pass | 11,281.8–12,414.1 / 16,220.8–19,358.1 µs | 23,783.6–24,749.9 / 31,274.1–39,099.8 µs | 35,066.3–37,176.3 / 47,160.3–58,105.5 µs | 1 / 800 / 800 |

Values are ranges of per-run percentiles across three release runs. Combined percentiles come from
the combined frame samples, not a sum of the phase percentiles. Layout API time exceeds recompose API
time in this workload, but the API timings do not partition layout preparation, measurement, or placement.
The forced pass is a control, not an ordinary fallback. For the separate origin-only comparison, see
[the P4 implementation notes](retained-runtime-plan.md#p4-first-slice-origin-only-layout).


### Layout phase breakdown and bring-into-view traversal

Run `cargo bench --locked -p winia --features bench-internals --bench recompose -- layout-phases` to measure one changed label in an 800-row tree. Each release run uses 100 warmup frames and 400 measured frames of the detailed arm. Every frame performs one label restart, then a full `Composer::layout`; the harness checks 400 label readers, zero root or row executions, four real measure calls per frame, and 4001 physical arena slots. There is no drawing or GPU submission.

| Phase, initial three-run breakdown | p50 range | p95 range |
| --- | ---: | ---: |
| Recompose API | 64.2–65.2 µs | 69.5–70.5 µs |
| Layout API | 381.8–385.2 µs | 399.4–414.4 µs |
| Transaction snapshot | 53.1–54.6 µs | 58.2–59.6 µs |
| Invalidation propagation | 65.3–65.7 µs | 69.9–70.9 µs |
| Recursive measure and placement | 93.2–94.4 µs | 100.5–103.7 µs |
| Exclusive policy measure | 32.8–33.0 µs | 36.6–38.0 µs |
| Exclusive policy placement | 0.6–0.7 µs | 0.7–0.8 µs |
| Subcomposition adoption | 0.0–0.0 µs | 0.1–0.1 µs |
| Index and dirty bubbling | 86.6–87.2 µs | 91.7–94.3 µs |
| Dependencies and selection | 54.6–55.5 µs | 59.3–63.5 µs |
| Commit and cache pruning | 18.3–18.6 µs | 19.3–23.2 µs |
| Callbacks and publication | 7.3–7.4 µs | 8.3–9.8 µs |

Placement is performed inside the recursive measurement walk, rather than in a separate whole-tree phase. The policy timers exclude nested policy measure/place time, so their totals do not count descendants twice. Other phase intervals partition the layout body; small timer and bookkeeping costs are included in the reported phases.

The callback-dispatch phase checks whether any modifier carries a position callback and whether any carries a bring-into-view requester. A merged single-scan variant of those two passes was measured in three interleaved comparisons: legacy versus single-scan layout API p50 values were 382.6/382.1, 382.7/381.8 and 387.5/385.2 µs, and dispatch p50 values were 7.4/7.4, 7.3/7.3 and 7.5/7.4 µs. Both differences sit inside run-to-run variation, and with only one feature present the merged pass performs an extra check rather than fewer, so the experiment was reverted; production keeps the two separate `any` passes.

The benchmark-only phase profiler is enabled by `bench-internals`; it is not present in default builds. `position_callback_bring_into_view_runs_in_the_same_layout_pass` pins the semantics these phases rely on: a request queued from a position callback is consumed in the same layout pass and starts a scroll animation toward the requested offset.




### The reuse index only rebuilds when the tree changed shape

`collect_layout_index` rebuilds `slot_key → NodeHandle` for the whole tree on every pass, and it mixes
two jobs that depend on different facts: the map depends on the tree's **shape** (allocation,
removal, adoption, a materialization pass), the dirty bubbling on **which nodes are dirty**. Each now
has an epoch — `mark_structure_changed` and `mark_node_dirtied` record when those writes happen — and
a pass whose shape epoch did not move keeps the map it holds, while a pass whose dirty epoch moved
runs `collect_layout_bubble`: the same post-order walk without key insertion.

Two costs went away together. The walk itself was 77 µs at 4001 slots, 49 µs of it key insertion; and
because the transaction `std::mem::take`s the map before a pass, the rebuild also allocated a fresh
4001-entry map every frame. The transaction now takes the map only when a rebuild is going to run.

`-- layout-index` (800 rows, one row changes per frame, 100 warmup frames + 400 measured frames per
arm, alternating call order):

| Run | Index phase, kept / rebuilt | Layout body, kept / rebuilt |
| --- | ---: | ---: |
| 1 | 36.5 / 137.1 µs | 298.6 / 347.9 µs |
| 2 | 24.9 / 103.4 µs | 211.6 / 290.5 µs |
| 3 | 24.3 / 107.9 µs | 207.1 / 321.0 µs |

The part split comes from `-- index-walk-parts` (4001 slots, 9 samples × 200 passes): child traversal
24.0 µs, plus key insertion 72.8 µs, plus dirty bubbling 29.6 µs, full walk 77.3 µs. On a frame that
changed a label the shape is untouched, so the 49 µs of insertion buys nothing; the bubbling it still
needs is the 24 + 5.6 µs that remains.

A skipped rebuild is a claim about the tree, so the claim has a witness: under `cargo test` the pass
rebuilds into a scratch map and compares keys and handles, and
`a_layout_without_a_compose_keeps_the_reuse_index` asserts both that the map was kept and that the
bubble ran. The check is test-only on purpose — running it in a benchmark build would rebuild the map
the change exists to avoid.

### The dirty-key walk asked a hash lookup per node

With the cleanup split out, the phase table's "invalidation propagation" read 70.7 µs: 11.7 µs to
consume the pending invalidations and **59.0 µs to propagate them to ancestors**. `apply_layout_dirty`
visits every node once — a child that is dirty drags its parent with it — and asks, per node,
`dirty_keys.contains(&slot_key)`: 3201 lookups against a std `HashSet<u64>` on a pass that usually
holds one key.

These are the same identities the slot-key maps already hash: keys that have been through the
composer's `mix_key`, never attacker-supplied. `layout_dirty_keys` is now `SlotKeySet`, on
`SlotKeyHasher`, and `apply_layout_dirty` takes the membership test as a predicate so the std arm
stays compiled under `bench-internals` for the comparison.

`-- layout-dirty` runs both arms in one process (800 rows, one row changes per frame, 100 warmup
frames, 400 measured frames per arm, alternating call order):

| Run | Pre-mixed set: propagate p50 / p95 | std set: propagate p50 / p95 | Body, pre-mixed / std |
| --- | ---: | ---: | ---: |
| 1 | 33.6 / 38.8 µs | 60.0 / 66.7 µs | 270.5 / 297.4 µs |
| 2 | 33.2 / 40.3 µs | 59.8 / 64.9 µs | 272.7 / 299.2 µs |

The walk itself costs about 10 ns per node; the hashing was more than half of its time. Expressed as
a share of the pass, the change is 26–27 µs of a 297 µs layout.

### Subscription cleanup ran every frame, and rebuilt its live set with SipHash

The phase table's "dependencies and selection" row was another bucket. Its nested rows at 4001 slots
split 58.8 µs into 0.3 µs for recording reads, 0.4 µs for applying the forward map, 3.4 µs for
reindexing selection registrars and **54.7 µs for `cleanup_signal_subscriptions`** — the prune that
keeps the composer's subscription set equal to the live readers.

Two separate items were inside that 54.7 µs.

1. The prune builds a live-id set by folding every slot read (about 1600 ids in this scene) and then
   answers membership for every subscribed signal. That set was a std `HashSet` and paid SipHash on
   u64 identities that are neither sequential nor attacker-supplied. It is now `StateIdSet`, on the
   same `SlotKeyHasher` the slot-key maps already use, and `retain_signals` gained a predicate form
   (`retain_signals_where`) so a caller holding that set does not convert it back for the call.
2. The prune ran on every layout pass. A pass whose dependency graph did not move leaves the
   subscription set equal to the live set, so the prune cannot remove anything. It now runs only
   when the forward layout map moved (`changed`), when a read was recorded for a slot that never
   measured (those reads are dropped below the loop, so their signals must be pruned), or when the
   pass is rootless and clears the graph wholesale. A failed pass needs no help: its dependency-frame
   guard restores the queue to the signal set it had before the pass.

`-- layout-cleanup` runs both arms in one process on the same 800-row scene (one row changes per
frame, 100 warmup frames, 400 measured frames per arm, alternating call order):

| Run | Prune when moved: body p50 / p95 | Every frame: body p50 / p95 | Cleanup, moved / every frame |
| --- | ---: | ---: | ---: |
| 1 | 296.8 / 331.8 µs | 324.1 / 367.5 µs | 0.1 / 21.2 µs |
| 2 | 289.5 / 318.8 µs | 312.4 / 346.2 µs | 0.1 / 20.9 µs |

The every-frame arm still pays about 21 µs where the same code with SipHash paid 54.7 µs in the
phase-table run, so the hasher alone is worth roughly 34 µs on the passes that do prune. Skipping the
prune takes the scene from a 346.9 µs layout body to 289.5–296.8 µs.

### The transaction snapshot was copying a read map the frame does not touch

The phase table's "transaction snapshot" row is itself a bucket. `LayoutTransaction::new` captures the
geometry of every arena node and clones the maps a failed pass has to restore, so two timers inside it
report the split (`-- layout-phases` prints them as nested rows). At 4001 slots and 400 measured frames
they read:

| Sub-phase | p50 | p95 |
| --- | ---: | ---: |
| Node geometry capture | 15.2 µs | 17.0 µs |
| Map and queue clones | 44.4–47.5 µs | 51.5–58.4 µs |

inside a transaction of 59.6–63.7 µs. The arena-wide capture — the item the design notes assumed was the
transaction's cost — is the smaller half. The sizes the same run prints name the rest: the forward
layout-read map held **1600 entries per frame**, `layout_deps` 1 state, the dirty-key set 1 and the
pending batch 0. Two entries per row, the row scope and its label, so the deep clone allocated and copied
1600 `HashSet`s that a one-row frame never rewrites; it rewrites one or two.

The forward map is now captured as pre-images. `Composer::set_layout_slot_read` records the entry it is
about to overwrite, and a panic replays the log in reverse: the earliest pre-image of a key is applied
last and wins, which is why the log needs no per-frame dedup set. All four writers of the map live in
`Composer::layout`, so the log is a composer field rather than a thread-local, and nested composers stay
isolated. A successful pass clears the log; a rollback consumes it.

`-- layout-snapshot` compares both arms in one process: the same 800-row scene twice, 100 warmup frames
and 400 measured frames per arm, alternating call order so thermal drift hits both equally.

| Run | Deep clone transaction p50 / p95 | Pre-image log transaction p50 / p95 | Deep clone body p50 / p95 | Pre-image log body p50 / p95 |
| --- | ---: | ---: | ---: | ---: |
| 1 | 94.7 / 130.8 µs | 29.3 / 47.9 µs | 555.6 / 693.7 µs | 457.2 / 578.3 µs |
| 2 | 88.1 / 129.0 µs | 31.9 / 49.5 µs | 560.0 / 695.5 µs | 476.0 / 585.3 µs |
| 3 | 112.5 / 180.8 µs | 38.4 / 81.8 µs | 657.6 / 928.7 µs | 554.5 / 787.5 µs |

The transaction difference is 59–74 µs, and the layout body difference is larger, 98–103 µs, because the
deep-clone arm also drops 1600 sets inside the pass. That drop is charged to "commit and cache pruning",
which the single-arm runs put at 1.0–1.1 µs after the change against 18.3–18.6 µs in the table above.
Those single-arm totals are not comparable to that table: the session behind it measured a 442 µs body,
and re-running the same arm here gives 509.9–528.6 µs with every other phase 20–30% higher, so the
same-build comparison above is the only clean measurement of the change. The deep-clone arm stays
compiled under `bench-internals` for a future comparison; production has only the pre-image log.

Rollback coverage: `test_layout_dependency_panic_rolls_back_new_subscription` now also asserts that the
forward read map holds no panic-only signal after the unwind and that the pre-image log was consumed.
The forward-map tests that predate this change (rootless clear, removed slot, untouched cached slot
keeping its reads) pass unchanged.

### A queued bring-into-view request no longer clones child lists

Run `cargo bench --locked -p winia --features bench-internals --bench recompose -- layout-requesters`.

The walk that consumes queued bring-into-view requests visits the tree once to find the target and again to reveal it, and each visit used to clone the node's child list before recursing. The production path indexes the arena in place instead (`walk<const CLONE_CHILDREN: bool>`, with the clone arm kept behind `bench-internals` for comparison). Both arms pass the same request-handling assertions: the queue drains, the target offset resolves, and the scroll animation starts.

The isolated walker benchmark `relocation-walk` traverses a 4001-node tree with 100 warmup frames and 500 samples per arm:

| Arm | Empty queue p50 / p95 | One queued request p50 / p95 |
| --- | ---: | ---: |
| Clone children | 67.9 / 74.7 µs | 67.7 / 73.5 µs |
| Index children | 32.4 / 38.0 µs | 32.4 / 38.2 µs |

In a real layout the request is dispatched inside the callback-dispatch phase, so that is where the difference appears. `layout-requesters` builds 800 rows (3201 arena slots) under a scrolling root, attaches the requester to one nested row, queues one request per frame, and alternates the screen origin. Three release runs, 100 warmup frames and 500 measured frames per arm:

| Run | Clone total p50 / p95 | Index total p50 / p95 | Clone callbacks p50 / p95 | Index callbacks p50 / p95 |
| --- | ---: | ---: | ---: | ---: |
| 1 | 278.8 / 309.8 µs | 258.0 / 291.4 µs | 63.8 / 69.3 µs | 45.3 / 50.1 µs |
| 2 | 274.8 / 305.7 µs | 256.2 / 285.8 µs | 64.0 / 69.1 µs | 46.3 / 50.0 µs |
| 3 | 286.3 / 313.4 µs | 266.2 / 292.0 µs | 63.8 / 68.3 µs | 46.2 / 49.7 µs |

The 18–21 µs total difference is almost entirely the callback phase (17.5–18.5 µs); the remaining phases of this frame are unchanged. Dispatching a queued request therefore costs about 46 µs of callback work here, down from about 64 µs.

Two artifacts are worth recording. An earlier version of this benchmark queued the request on the root `Column` and reported its numbers as an origin-only comparison; the requester's own tick state lands in `slot_deps`/`pending_ids`, so the origin-only fast path refuses the frame and an ordinary layout runs instead. The label and the measurements above were corrected for that. Separately, `child_list_traversals_serve_the_same_request` compares the two arms under `bench-internals`; the production arm is the index path, and the default tests cover request consumption without the clone arm compiled in.

## Layout rollback restores geometry from the first-write journal

Run `cargo bench --locked -p winia --features bench-internals --bench recompose -- geometry-journal`.

`LayoutTransaction::new` no longer captures nine geometry fields for every arena slot. A journal
frame records a node's pre-image the first time the measure engine, a policy boundary, the
placement-only replay, the root size write, subcomposition adoption or `free_node` is about to
write it. Rollback restores those entries in reverse; nodes that were never written keep their
geometry, and every remaining node is still marked dirty for the full retry. The old capture stays
behind the test-only `geometry_snapshot_oracle` switch, where rollback compares each journal entry
with it as before.

Same-binary A/B on the 800-row tree with one row changing per frame (100 warmup frames, 400 measured
frames per arm, alternating call order every frame):

| Run | With geometry capture: layout API p50 / transaction p50 | Journal only: layout API p50 / transaction p50 |
| --- | ---: | ---: |
| 1 | 144.00 / 18.50 µs | 133.50 / 9.80 µs |
| 2 | 146.80 / 18.40 µs | 136.10 / 9.90 µs |
| 3 | 143.90 / 18.20 µs | 133.70 / 9.60 µs |

The transaction phase drops by 8.5–8.7 µs and the layout API by 10.2–10.7 µs in these runs. One
further run hit a system-load spike in the layout total (166.20 to 195.00 µs layout API) while its
transaction p50 still fell from 22.40 to 11.20 µs; that run is not used for the layout total.
The single-arm `layout-phases` run before the change reported a 13.4 µs transaction and a 146.5 µs
layout API, and after the change 5.8 µs and 136.9 µs; the phases tool times the remaining pass-start
loop (scroll-limit probes and dirty-mark reset), which is why its transaction number is lower than
the A/B transaction phase in both arms.

Rollback coverage: `a_layout_panic_restores_every_geometry_field_of_the_snapshot` runs once with
the journal alone and once with the oracle capture, and
`a_layout_panic_after_a_real_child_measure_restores_engine_written_scroll_fields` runs on the
default journal path.

### Scroll limits leave the pass-start scan

The same `-- geometry-journal` command now compares two arms that differ in both snapshot costs:
the oracle arm keeps the per-node geometry capture and the whole-tree scan for scroll states, while
the journal arm records only states a writer actually touches. Three more runs on the 800-row tree:

| Run | Oracle-capture arm: layout API p50 / transaction p50 | Journal-only arm: layout API p50 / transaction p50 |
| --- | ---: | ---: |
| 1 | 172.60 / 22.00 µs | 154.90 / 4.90 µs |
| 2 | 175.60 / 21.90 µs | 156.90 / 5.00 µs |
| 3 | 170.00 / 21.20 µs | 151.50 / 4.80 µs |

Round 23's journal arm measured a 9.6–9.9 µs transaction p50; the new journal arm measures
4.8–5.0 µs. The whole-tree `vertical_scroll_state` / `horizontal_scroll_state` scan that the journal
arm no longer runs accounts for about 4.8 µs. Absolute layout times were higher in this session
(the single-arm `layout-phases` run reported a 159.0 µs layout API and a 114.5 µs measure+place
phase, against 136.9 and 97.3 µs at the end of round 23) and the oracle arm is correspondingly
higher than round 23's capture arm, so only the same-binary differences are read.

A scroll-limit write-back is recorded by `record_scroll_limit_preimage` before the measure engine
sets a plain scroll container's limit, and before the lazy list and staggered-grid policies set
theirs. Rollback restores the old limit through `set_backchannel`, without notifying readers;
`a_failed_layout_restores_the_scroll_limit_and_the_retry_rewrites_it` checks the value, the still
queued retry notification and the next successful pass.

### A flex layout without weights skips the weighted pass

Run `cargo bench --locked -p winia --features bench-internals --bench recompose -- flex-unweighted`.

`measure_flex` used to allocate `allocated_main: Vec<Option<f32>>` for every child, then make a
second pass over all children only to find that none carries a `weight` modifier, and a third pass
over `allocated_main` for the weighted-space sum. It now counts weighted children during the first
pass and, when that count is zero, skips the allocation, the second pass and the weighted-space
sum. Weighted trees run the same code as before.

Same-binary A/B on the 800-row independent tree (100 warmup + 400 measured frames per arm,
alternating call order; the "runs phase 2" arm restores the old behavior through
`bench_set_flex_weighted_pass`):

| Run | Runs phase 2: layout API / flex body p50 | Skips phase 2: layout API / flex body p50 |
| --- | ---: | ---: |
| 1 | 147.20 / 48.30 µs | 144.90 / 47.00 µs |
| 2 | 148.40 / 48.60 µs | 145.00 / 46.90 µs |

In these two clean runs the layout API drops by 2.3–3.4 µs and the flex body by 1.3–1.7 µs. A
third run was noisy (layout API 190.80 vs 162.00 µs, flex body 56.30 vs 53.30 µs) and is not used.
A pre/post pair of single-arm `layout-snapshot` runs agrees in direction (flex body 53.50 µs
before, 49.40–50.80 µs over three runs after) but mixes builds, so only the same-binary table is
read for the result.

### The reverse layout table is copied only when a pass rebuilds it

Run `cargo bench --locked -p winia --features bench-internals --bench recompose -- layout-deps-snapshot`.

The layout transaction used to deep-clone `layout_deps` up front on every real pass. The table is
only replaced when the forward read graph moved (`changed || place_changed`, which calls
`rebuild_layout_reverse_deps`, or the rootless clear), so the copy now happens there, through
`LayoutTransaction::capture_layout_deps`, and a pass that leaves the graph alone keeps the snapshot
empty. Rollback restores the table only when the snapshot holds one. The benchmark compares the
old up-front clone with the lazy capture in one binary through `bench_set_clone_layout_deps`, on
the 800-row independent tree where one row's text changes per frame and the read set does not move
(100 warmup + 400 measured frames per arm, alternating call order):

| Run | Up-front clone: transaction / layout API p50 | Capture on rebuild: transaction / layout API p50 |
| --- | ---: | ---: |
| 1 | 4.10 / 130.50 µs | 3.60 / 128.20 µs |
| 2 | 4.00 / 125.10 µs | 3.50 / 123.60 µs |
| 3 | 4.00 / 126.00 µs | 3.40 / 124.50 µs |

The transaction drops by 0.4–0.6 µs and the layout API by 1.5–2.5 µs in all three runs. The
`layout body` medians move with the API (172.3 → 169.0, 134.4 → 131.8, 132.5 → 130.6 µs).
`a_lazy_layout_dependency_snapshot_restores_the_table_it_captured` checks the capture and restore
in isolation; `runtime::composer::tests` reports 151 passed.

## The compose dependency snapshot: what the eager copy costs

The compose transaction still snapshots six dependency maps, the two dirty-key sets and the removed
slot keys on every attempt (`ComposeDependencyTransaction::new`). The `compose-snapshot` arm prices
that copy without changing it: the 800-row text tree reads a container-owned tick every frame, so the
root composes (all rows Skip) and the snapshot is rebuilt 250 times per arm; 50 warmup and 200
measured frames, alternating call order:

| Arm | recompose API p50 / p95 | snapshot build p50 / p95 |
| --- | ---: | ---: |
| snapshot built | 1463.3 / 2694.9 µs | 107.1 / 212.3 µs |
| snapshot skipped (bench arm) | 1298.7 / 2499.5 µs | 0.0 / 0.1 µs |

The difference between the arms (165 µs) is the snapshot plus its effect on the allocator. An
earlier run of the same binary measured a 123.4 µs snapshot and a 147 µs gap (1700.6 µs API), so
read the copy as ~110–125 µs and roughly 7 % of this heavy frame; machine load moves the API share. It is kept eager for now: the real application frame in
`docs/frame-cost-probe-round.md` spends 263 µs on compose with a 15-node graph, where the same six
maps are two orders of magnitude smaller. Convert it only if a root compose over a large read graph
becomes the target; the arm above is the number such a round has to beat.

## Re-running any of this

The benchmark's own traps are documented in the file where they bit, and the phase splits used for the
investigations are kept as unversioned patches in the working tree:
`target/probe/layout_trace.patch` (`WINIA_LAYOUT_TRACE=1`), `target/probe/compose_trace.patch`
(`WINIA_COMPOSE_TRACE=1`), `target/probe/skip_prof_full.patch` and `skip_prof_refined.patch`
(`WINIA_SKIP_PROF=1`, the per-call profile that found the quadratic read, then the compose floor), and
`target/probe/p2_layout_prof.patch` (the layout-internal split that found the map clone and the two
`children` clones). They are throwaway instrumentation, not part of the framework: apply one with
`git apply` to the revision it was taken on (`1940a7a` for the compose profile, `6aeef1f` for the
layout one) and revert it before committing — `cargo bench` in a clean tree prints the tables above and
nothing else, and `cargo bench -p winia -- container` runs just the loop control scene.
