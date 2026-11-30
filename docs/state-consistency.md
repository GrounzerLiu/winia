# State consistency model

Status: describes behaviour at `v2 @ 746ff0e`. Every rule below is pinned by a test named in the
"Where it is enforced" column; if a test and this document disagree, the test wins and the document is
wrong.

For the reasoning behind this shape — and what a full Compose-style snapshot layer would cost — see
[`snapshot-feasibility.md`](snapshot-feasibility.md). This file is what a component author can rely on.

## 1. What a state is

One live value per state, `RwLock<T>` behind an `Arc`. A read clones the current value; a write stores
it. There are no per-snapshot records, no value history, and no rollback.

| Channel | Applies the value | Notifies | Bumps `global_version` | Use for |
| --- | --- | --- | --- | --- |
| `State::set` / `update` | immediately | immediately (dedup on `PartialEq`) | yes | anything a composable renders |
| `Animating` tick | immediately | yes, without waking the event loop (the drawing already asked for a frame) | yes | animation frames |
| `Visual` | immediately | nobody; bumps `visual_epoch` instead | no | draw-layer values |
| `Backchannel` | immediately | nobody | no | measurement write-back |

`set` of a value equal to the stored one is not a change: no version stamp, no notification. This holds
inside a batch too.

## 2. Writes and the global version

`GLOBAL_VERSION` is monotonic and bumped once per applied write, **before** the value is stored. The
order matters: a reader that samples the version around its computation only sees a movement it can
attribute to a write that became visible inside the window. Bumping after the store would leave a gap
where the value is new and the version old, and such a reader would accept a pair that never existed.

Deduplicated writes do not move it.

## 3. Batches: atomic publication, not atomic visibility

```rust
write_batch(|| {
    a.set(1);
    b.set(2);
});
```

Guaranteed:

1. **Eagerly applied.** The writer reads its own writes inside the closure.
2. **Published once.** Observers, `State::changes` collectors, and the composer's pending set see one
   change per touched state after the closure returns — a reader woken by the batch sees the finished
   pair, not half of it.
3. **Nested batches merge.** Only the outermost commits; an inner `write_batch` is just its closure.
4. **A panic still publishes.** The values are already applied, so leaving observers unwoken would be
   worse than a spurious wake. The panic propagates.
5. **Each write keeps its own version stamp**, so the version still orders writes against the values
   they published.

NOT guaranteed:

- **Thread-scoped.** A write from another thread while the batch is open is published immediately, as
  its own batch of one. Making it global would mean blocking unrelated writers behind whichever thread
  opened the batch.
- **Not reader isolation.** A reader on another thread can still observe `a` already updated and `b`
  not yet, if it reads between the two `set` calls. The batch makes *publication* atomic; it does not
  make the values change at one instant for every reader.
- **No diffing.** A state written twice in one batch notifies once even if the net effect was nil.

## 4. Reads inside a compose pass

A pass records its start version. A read that observes a state written **after** the pass began by
**another** thread is a torn pass: two reads in one composition saw different worlds.

In debug builds this is counted (`state::torn_pass_reads()`), and the first occurrence per process
prints `[torn-pass] a read observed a mid-pass write from another thread`. Writes the pass made itself
are excluded — a component setting state while it builds is the normal pattern.

Limits of the instrument, stated so nobody reads more into it:

- debug builds only (the per-state version stamp it reads is compiled out in release);
- it covers composition, not the measure pass that follows;
- `Visual` and `Backchannel` writes never stamp anything, because they notify nobody.

So a clean run means "the framework's own tests do not trip it" — not that a host application with
worker threads cannot. The pass gate in `snapshot-feasibility.md` (option C) stays deferred until a
real application trips the counter.

## 5. Derived values

Both derivations are *best effort*, and differently so:

| API | Consistency | Holes |
| --- | --- | --- |
| `remember_derived_state(ctx, f)` | seqlock: sample version, compute, recompute if it moved (max 4 attempts) | past the bound the last result is published; the version is process-wide, so unrelated writes can consume attempts |
| `DerivedValue::get()` | per-dependency revision check; recomputes when any state it read was written | a computation that tracks nothing is never cached; the check and the return are not atomic, so a write landing in between yields one stale value |

Neither makes a multi-state *write* atomic across threads. That is `write_batch`'s job, and only
within one thread.

## 6. What to do in practice

- Publishing a set of values that must be read together: `write_batch`. Do it on the thread that
  observes them (the UI thread) when the reader is a composition.
- Needing a stable multi-state read across threads: there is no API for it. Read one state at a time,
  or carry the pair in a single `State<(A, B)>` and write it in one `set`.
- Needing rollback: not provided. A failed operation should compute its result first, then write.
- Watching for a torn pass in an application: run a debug build and watch `torn_pass_reads()`.

## 7. Where it is enforced

| Rule | Test |
| --- | --- |
| a batch applies eagerly and publishes once, with one version stamp per write | `a_write_batch_applies_eagerly_and_publishes_once` |
| a batch makes a pair visible together | `a_batch_makes_a_pair_visible_together` |
| nested batches commit with the parent | `a_nested_batch_commits_with_its_parent` |
| a panicking batch still publishes | `a_panicking_batch_still_publishes` |
| an equal write neither stamps nor notifies, inside a batch | `an_equal_write_inside_a_batch_neither_stamps_nor_notifies` |
| a foreign thread's write is not folded into an open batch | `a_foreign_thread_write_is_not_folded_into_an_open_batch` |
| a foreign mid-pass write counts as a torn read | `a_foreign_mid_pass_write_is_counted_as_a_torn_read` |
| a pass's own write, and a nested pass's write, do not | `a_write_from_the_pass_itself_is_not_a_torn_read`, `a_nested_pass_write_is_not_a_torn_read` |
| a batched write is stamped where it committed | `a_batched_write_stamps_the_version_it_committed_at` |
| a visual write bumps the paint epoch | `a_visual_write_bumps_the_paint_epoch` |
| a cached `DerivedValue` re-registers its reads | `a_derived_value_cache_hit_still_registers_the_read` |
| an untracked derivation is never cached | `a_derivation_without_tracked_reads_is_never_cached` |

`cargo test -p winia --lib runtime::state` runs everything above except the two `DerivedValue` rows,
which are in the composer suite: `cargo test -p winia --lib composer::tests`.
