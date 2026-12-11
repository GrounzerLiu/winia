# Scoped recomposition: re-entering only the dirty scope

This is a design note, not a description of shipped behaviour. It records why one dirty scope
costs a whole-tree pass today, what Compose does instead, and the three ways to get closer to
Compose's cost model in this engine. Measurements come from the probe described in
[`frame-pipeline.md`](frame-pipeline.md) §2 (a `Column` of `Text` rows with one `State` read inside
a restartable group of its own, written every 16 ms).

```mermaid
---
title: two recomposition models
---
%% See docs/scoped-recomposition.md.
flowchart TB
    subgraph now["today: re-enter from the root"]
        w["State::set"] --> p["mark the root-to-scope path dirty"]
        p --> root["root content closure re-runs"]
        root --> anc["every ancestor lambda re-runs"]
        anc --> kids["all children rebuild their bodies"]
        kids --> one["the one dirty scope finally re-runs"]
    end
    subgraph target["scoped: re-enter only the dirty scope"]
        w2["State::set"] --> mark["mark the scope dirty"]
        mark --> inv["invoke the stored lambda of that scope"]
        inv --> done["nothing else runs"]
    end
```

## 1. The problem, measured

| tree | one pass, dev | one pass, release |
| --- | --- | --- |
| 300 `Text` rows | 7.2 ms | 1.1-1.4 ms |
| 900 `Text` rows | 27-35 ms | 3.2-4.2 ms |
| 300 raw leaves | 2.4 ms | 0.32 ms |

Only ONE scope is dirty in that probe, and in the demo only one row ever is. The pass still runs
from the root because `SlotTable::mark_dirty_path_scope` marks every ancestor of the invalidated
scope, so each ancestor's content lambda re-runs, and re-running a container re-creates its
children — every child body executes again even when its own slot is Clean. The raw-leaf row is
what the same pass costs when the bodies are trivial, so the framework plumbing is ~0.85 us per
node in release and the rest is component bodies.

Target: a pass whose cost is proportional to the dirty scope, not to the tree that contains it.

## 2. What Compose does

Compose stores, per restartable group, the lambda that produced it
(`RecomposeScopeImpl.block`). A `State` write invalidates the scopes that read it. The composer
then re-invokes exactly those lambdas, with its slot cursor moved to the group; the ancestors are
not re-executed, and their children are not re-created.

Two properties make that work: the lambda is a stable object that outlives the frame, and it
captures *state objects*, not values — so re-running it reads the current value from the state
rather than a copy taken when it was created.

## 3. Why this engine cannot copy it directly

| constraint | today | what a stored-lambda model needs |
| --- | --- | --- |
| closure lifetime | `impl FnOnce(&mut ColumnScope)` — invoked eagerly, never stored (212 call sites) | `for<'a> Fn(&'a mut ComposeCtx)` + `'static`, so it can outlive the frame |
| closure ownership | may capture borrowed locals (`&mut`, slices of the caller's data) | must own everything it captures |
| captures | values are commonly captured (`let label = format!(..)`) | must capture handles (`State`), or re-entry shows the value from when the lambda was made |
| slot navigation | cursor walks down on the way in | must be able to move the cursor back to a nested group by path |

The first three are API and semantics changes with a compiler-visible migration cost; the fourth
is mechanical (`SlotTable` already keeps a `path: Vec<usize>` cursor).

## 4. Three designs

### A. Stored-scope model (Compose-faithful)

- `Slot` gains `content: Option<Box<dyn Fn(&mut ComposeCtx)>>`, written on Enter.
- `State::set` records the invalidated keys only; `mark_dirty_path_scope` goes away.
- `recompose` walks `composer.dirty_scopes`, and for each: descend `SlotTable.path` to the group,
  invoke the stored lambda, unwind.
- Container `build` signatures gain `+ 'static`; the scope wrappers (`ColumnScope<'_,'_>`) have to
  become something a stored closure can construct from `&mut ComposeCtx` alone.

Effort: several days of framework work plus a migration of every content closure and every user
call site that borrows. Expected result: the 300-row pass above drops from 1.1-1.4 ms to the
cost of one row (~1 us) plus the invalidation bookkeeping.

Risk: value captures become a silent correctness hazard. The rule has to become "a content lambda
captures handles, never values", and nothing in the type system enforces it for a `String` a user
computed above the closure.

### B. Claim protocol plus component memoization (staged, no API break)

- Add `ctx.claim_unchanged()`: a component that has compared its parameters cheaply can mark its
  slot as unchanged; materialization keeps the previous node instead of rebuilding it.
- Hot components (`Text`, `Icon`, `Divider`, `Spacer`) compare a cheap key first (content hash +
  resolved style key) and return before doing any real work when the key matches and the slot is
  Clean.

Effort: one to two days, no API break. Expected: the body half of the pass shrinks 3-5x on
text-heavy pages (300 rows: ~1.2 ms -> ~0.3-0.4 ms in release). It does not remove the walk and it
does not help expensive non-leaf components.

This is also the first half of A: `claim_unchanged` is the same protocol A needs to keep a clean
subtree alive without re-running it.

### C. Function-component re-entry (middle)

- Components that take owned props (no closure) can be stored as `(fn pointer, props)`, and the
  composer can re-invoke them without their parent.
- Containers keep eager closures, so a dirty leaf inside a container is still reached by re-running
  the container — but the container's children are not rebuilt unless their props changed.

Effort: two to three days; medium risk (props must be `'static` + comparable). Gain approaches B for
leaves and adds the re-entry machinery A needs.

## 5. Recommendation

1. **B now**: `claim_unchanged` plus the hot components. It is small, reversible, and pays for
   itself on every list page; it also lands the protocol the other two designs build on.
2. **C next**: the re-entry machinery (store a component's props and invoke it directly) proves the
   slot-cursor re-entry on one component kind, which is the risky half of A.
3. **A only with a migration plan** for the 212 content closures and the capture rule, since it
   changes what user code is allowed to capture.

Each step is independently measurable against the table in §1, and step 2 makes the stored-lambda
work in step 1 of A purely mechanical.

