# UI tests (interface-level integration tests)

The suite spawns real fixture processes with a Skia Graphite/wgpu window and render loop, injects
input (click/scroll/drag), and asserts UI state from tree JSON. This verifies recomposition, layout and
multi-window behavior through the same backend used by applications. See `docs/rendering-backends.md`.

**Fixtures are separate from examples**: examples only demonstrate; the UI suite uses the scenarios
under `tests/ui_fixtures/`, one responsibility per case (Given/When/Then). Every scenario compiles
into the SAME `fixture_all` binary (selected by `argv[1]`) and the harness spawns one process per
case — isolation is unchanged, but the whole suite links skia once (see "adding a scenario").

## Architecture

```
cargo test --features debug-server
        │
        ├─ tests/ui/mod.rs       UiTest wrapper (process management + pipe protocol + assertion helpers)
        ├─ tests/ui_test.rs      scenario assertions (41 cases) + the pixel-read parser tests
        ├─ tests/ui_fixtures/    fixture sources + fixture_all.rs (the single dispatcher)
        └─ tests/{event_flow,layout_snapshot,render_snapshot}.rs  library behavior snapshot tests
                │
                │ stdin pipe (commands)        stdout pipe (responses)
                ▼                             ▲
        ┌───────────────────────────────────────────┐
        │  fixture process (target/debug/fixture_all.exe)│
        │  built with --features debug-server (pipe)   │
        └───────────────────────────────────────────┘
```

### Pipe protocol (debug-server feature, `winia/src/debug.rs`)

| Command | Purpose | Response |
|------|------|------|
| `c x y` | Click (hit test + on_click) | `ok click` |
| `d x y` / `m x y` / `u` | Press / move / release (drag selection) | `ok …` |
| `k <key>` | Keyboard event | `ok key` |
| `text <value>` | Text/IME commit event for the focused field | — |
| `focus_next` | Advance focus through the real Tab traversal | — |
| `request_focus <node-id>` | Focus a node by tree id | — |
| `target <window-id>` | Target subsequent inputs at that window (default 0) | — |
| `dir ltr\|rtl\|auto` | Test-only ambient layout-direction override (`auto` restores) | — |
| `s <dy>` / `s <dx> <dy>` | Scroll | `ok scroll` |
| `w <w> <h>` | Window resize in logical px (goes through the real `request_surface_size` → `SurfaceResized` path) | — |
| `t` | Tree JSON (**single line**, stdout prefix `TREE:`) | `TREE:[{window,root},…]` |
| `sem` | Semantics tree of the last rendered frame (stdout prefix `SEMANTICS:`) | `SEMANTICS:{…}` |
| `px <x> <y>` | One pixel of the last captured frame (stdout prefix `PIXEL:`) | `PIXEL:x y rgba` |
| `tr [n]` | Last n animation-trace records (NDJSON; empty without the `anim-trace` feature) | `TRACE:…` |
| `trj [n]` | Last n animation-trace records as one JSON array | `TRACE_JSON:[…]` |
| `fp` | Compose+layout rounds of each frame rendered since the last `fpc`, oldest first (stdout prefix `FRAME_PASSES:`) | `FRAME_PASSES:frames=2 multi=1 passes=2,1` |
| `fpc` | Forget the recorded frames, so the next reading starts at the input under test | — |
| `save <path>` | Write the last captured frame (send `r` first) to a PNG | `SAVED:<path> 630x780` |
| `r` | Screenshot (path printed to stderr) | — |
| `q` | Graceful exit (force_shutdown → event loop returns) | — |

`fp` is what a test uses to see a change the tree cannot show: ONE frame that ran two compose+layout rounds
is a frame that caught up with its own measurement, while two frames of one round each is a one-frame lag.
`a_resize_frame_covers_its_new_viewport_within_one_frame` asserts exactly that difference (and reports the
latter with the convergence disabled — see `docs/lazy-column.md` 2.9).

The recording runs once per rendered frame and was measured at **370 ns/frame** (`debug::request_tests::
recording_a_frame_s_passes_is_cheap_enough_for_the_frame_path`), i.e. ~0.03% of the 1253 µs release frame
in `docs/frame-cost-probe-round.md`. That is why it is always on in `debug-server` builds rather than behind
a switch: a gate would add a state machine to save three hundred nanoseconds. Builds WITHOUT the feature
carry none of it — `crate::debug` is a set of no-op stubs there.

- Commands go over the **stdin pipe** (line-separated); tree responses come back on the **stdout pipe** (the `TREE:` prefix — tests filter by prefix).
- The tree JSON is a **multi-window format**: `[{"window":<id>,"root":[...]}, …]` — each window is stored
  independently (`update_tree(window_id, json)`) without overwriting the others; when a window closes, `remove_tree` cleans up the entry.
- The tree JSON must be **compact single-line**: `build_node_json` does not emit newlines internally (println would split multiple lines apart,
  and UI tests reading line by line could not reassemble the full JSON — a lesson from history).
- NaN/Inf in the tree JSON are formatted as 0 (serde_json rejects NaN — a lesson from history).
- DevTools-injected events (c/d/m/u/k/s) are consumed as a fallback in `new_events` — with multiple windows, when the main window is in the background
  RedrawRequested does not arrive (window_event is not called) → events get stuck in the queue (a lesson from history: after a child window opened,
  the second click stopped working).

### The `UiTest` wrapper (`tests/ui/support.rs`)

- `launch("counter")` spawns the exe (**killing leftovers of the same name first**, so an interrupted
  run cannot accumulate orphan processes) and waits for the first frame's tree (20 s, with diagnostics).
- **Serial lock**: every UI test shares one `TEST_SERIAL` mutex — the taskkill cleanup would otherwise
  kill a parallel test's freshly spawned process (learned the hard way: the first parallel version plus
  taskkill killed everything in a chain).
- `Drop` sends `q` for a graceful shutdown, waits 3 s, then kills: no window survives a failing test.
- Queries: `tree()` (the `t` command), `find(label)`, `find_tag`, `tag_node_id`, `all_texts`.
- Input: `click` / `tap` / `drag` / `fling_inside` / `swipe`, `scroll`, `resize`, `key`, `type_text`,
  `focus_next`, `request_focus`, `select_window`, `hover`, `long_press`, `double_tap`, `tap_tag`,
  `drag_tag`.
- Assertions: `expect_text` / `expect_text_timeout` / `expect_text_exact` / `expect_no_text`,
  `expect_tag` / `expect_no_tag` / `expect_tag_rect` / `expect_tag_size` / `expect_tag_position`,
  `expect_focused` / `expect_only_focused`, `expect_window_count` / `expect_overlay_count`,
  `expect_no_overlay_text`, `expect_semantics_name` / `expect_semantics_role`,
  `expect_no_animations` / `wait_animations_idle`, `expect_pixel_at_logical`, `save_png`, `trace`.
- Every wait uses `DEFAULT_WAIT` (5 s) unless changed globally with `set_default_timeout` /
  `with_timeout`, or for one call with the matching `*_timeout` / `*_within` variant.
- Generic waits: `wait_for_tag`, `wait_until`, `expect_eventually`.

`tests/ui_support.rs` includes this module outside a fixture, so the support crate is compiled
and its parser unit tests run even while the UI scenarios are being rebuilt.
- **Popup content** has its own three entry points, because the main-tree lookups deliberately
  skip popup entries (`expect_no_text` and friends are about the main window):
  `find_tag_in_overlay(tag)` — in WINDOW coordinates, since a popup's tree is in its own
  coordinates and the debug tree therefore emits each popup entry's `screen` origin —
  `click_overlay_tag(tag)` and `overlay_tag_is_focused(tag)`.
- **`click_until(x, y, timeout, cond)`**: click + poll the tree until the condition holds; lost clicks are retried automatically
  (up to 3 times) — **a known reliability problem of the debug click path** (see below).

## Known limitations (the debug simulation path)

1. **Occasional lost clicks / delayed tree refresh**: debug injection goes through `queue_event`; in winit `Wait` mode
   `RedrawRequested` occasionally does not arrive (the render breaks) → the state changed but the tree did not refresh. **A real mouse is fine** (only the simulated path).
   → For interactions that can get lost use the retrying variants: `click_until`, `click_tag_and_type_until`; use the polling variants for assertions
   (`expect_text_timeout`). Other cases use `click_tag` (one-shot) — paired with polling assertions that is enough,
   and the new pixel polling (`wait_centre_luma` requests a fresh capture on every re-read) itself wakes the render loop.
   Mitigated: DebugEvent is consumed as a fallback in `new_events` (the queue no longer stalls even with the main window in the background among multiple windows).
2. **Multi-window trees**: one `t` query returns **all windows** (sorted by window id) — a test can assert
   the main/child window contents at once (the `window_count()` helper). `find` returns the coordinates in the first matching window (a click is injected only into
   the parent window — child-window buttons are not clickable; closing goes through the main-window button).
3. **Port isolation**: each test uses its own debug port (incrementing from 9100), not the default 9998.
4. The stderr pipe **must be consumed by a reader thread** (unread, it fills up 64KB and blocks the fixture — a lesson from history).

## Running

```bash
cd winia
# Build the debug-server fixture exe first (ui_test spawns the exe directly; no cargo build is triggered)
cargo build --bin fixture_all --features debug-server
# Run all tests (UI tests included — serial ~60s; see load sensitivity below)
cargo test --features debug-server
# Run only the UI tests
cargo test --features debug-server --test ui_test
```

Environment variable: `UI_TEST_STDERR=1` forwards the fixture stderr to the test output (for diagnostics).

⚠ Always pass `--features debug-server`. Without it the fixture binary is relinked *without* the
debug server, and every UI test then fails in the worst possible way: the child process stays alive
but is silent (no `TREE:` on stdout, no stderr), so `launch` burns all its attempts and panics with
`no first frame within 20s. alive=true, TREE responses=0, stdout so far: (empty)` — it looks like an
environment/window problem, not a build-flag problem.

⚠ The synthetic `c x y` click (`DebugEvent::Click`) is NOT the gesture path. It fires `on_click` and
focus, plus — in a popup — the full overlay sequence including the gesture up, but on the MAIN tree
it never enters `gesture_down`, so `on_tap` / `on_double_tap` / `on_long_press` cannot be driven with
it. Use explicit `d x y` / `u x y` for anything that lives on the gesture path (that is why every
fixture taps clickable buttons with `click_tag` but drives sliders and tap zones with down/up).

⚠ An overlay that dismisses on an outside press (`dismiss_on_outside` — every modal overlay, and a
`Popup` by default) CONSUMES the press that closes it: it does not reach the main tree. So a ui test
cannot drag main-tree content while such an overlay is open — the gesture's first press disappears
and the drag looks like it "did not arrive" (measured while writing `fixture_popup_drag`). Either
keep the gesture inside the overlay, or keep the overlay open with
`Popup::dismiss_on_outside(false)` / `Dialog::dismiss_on_outside(false)`; `click_passthrough`
tooltips are the one overlay that deliberately lets the press through.

## Adding scenario tests (following the test-case design principles)

1. Add a fixture file under `tests/ui_fixtures/` (**one scenario**, readable as Given/When/Then). It is
   NOT its own binary: it is a module of `fixture_all`, and its `pub fn main()` is what the dispatcher
   calls (it starts the event loop and never returns).
   ```rust
   //! UI-test fixture: <what the scenario is>
   use winia::prelude::*;
   #[composable]
   fn ui(ctx: &mut ComposeCtx) { /* the minimal scenario UI */ }
   pub fn main() { /* tokio rt + winia::run_app!(Window::new()...) */ }
   ```
2. Register it in `tests/ui_fixtures/fixture_all.rs`: a `#[path = "fixture_<name>.rs"] mod <name>;` line
   and one row in the `SCENARIOS` table (`("<name>", <name>::main)`). That table is the registry — it
   drives the dispatch and the usage message, so those two edits are all that is needed.
   ⚠ Each scenario still runs in its OWN PROCESS (the harness spawns `fixture_all.exe <name>` per test),
   so isolation is unchanged. What changed is the build: a scenario used to be its own `[[bin]]`, i.e.
   its own full link against skia plus its own ~30 MB executable and ~125 MB PDB (measured at 18
   fixtures: 538 MB of exes + 2.26 GB of PDBs, and every lib change relinked all of them — cargo links
   in parallel, which is where the memory spike came from). Now one scenario costs a module and a table
   row, and the whole suite links skia once.
3. Add the case to `tests/ui_test.rs`: `UiTest::launch("<name>")` → `expect_text` for the first frame →
   `find`/`find_tag` → `click_until` (retries a lost click) → assertions.
4. Build and run:
   ```bash
   cargo build --bin fixture_all --features debug-server   # the only fixture target while iterating
   cargo test -p winia --features debug-server --test ui_test <case name>
   ```
5. Run the suite and check for leftovers (`Get-Process fixture_all` should be empty).

## Test inventory

### UI integration (fixture-driven)

| Case | launch name (`UiTest::launch`) | Coverage (Given/When/Then) |
|------|---------|------------------------|
| click_updates_state_and_keeps_structure | click | click +1 three times → Count updates; the static rows do not collapse |
| toggle_switches_conditional_branch_exclusively | toggle | toggling twice → branches A ↔ B are mutually exclusive |
| subwindow_open_close_preserves_main_and_trees | subwindow | multi-window open/close → both window trees coexist (window_count 1→2→1) |
| scroll_container_keeps_content | scroll | scrolling ± → content survives without crashing |
| nest_structure_switch_cycles_stably | nest | cycling 6 times through 3 states → re-entering a state yields the same node count + the buttons do not drift |
| text_field_focus_input_and_backspace_update_state | text_field | click to focus, character-by-character input, Backspace, and status-text recomposition |
| text_field_password_and_multiline_states_update | text_field | password mask state, length threshold, Enter multi-line, and minLines geometry |
| text_field_error_readonly_and_disabled_states_are_enforced | text_field | error clearing, read-only/disabled input constraints, and focus semantics |
| top_app_bar_variants_collapse_and_restore_with_scroll | top_app_bar | Medium/Large heights, shared-scroll offset collapsing, and rollback restore |
| scaffold_fab_clicks_and_rtl_mirrors_without_changing_content_inset | scaffold | FAB clicks, the content inset, and the RTL BottomEnd mirror |
| a_popup_tap_zone_fires_the_tap_family_like_the_main_tree | popup_tap | tap + long-press in both arenas, driven with down/up |
| a_tap_survives_its_own_popup_moving | popup_slide_tap | the popup jumps 300 px on press; the tap must still fire (frozen arena origin) |
| a_popup_drag_target_also_taps_once | popup_tap | a tap+drag card in a popup: tap fires once, drag fires one start/one end (no double dispatch) |
| a_popup_double_tap_zone_fires_and_defers_its_single_tap | popup_tap | a popup's deferred single tap and double tap (`PendingTap` arena routing) |
| a_drag_inside_a_popup_reaches_the_same_value_as_in_the_main_tree | popup_drag | popup drag callbacks receive layer-local coordinates |
| a_modal_dialog_with_dismiss_on_outside_false_stays_open | dialog_dismiss | `dismiss_on_outside` honoured for a modal overlay, and the press still consumed |
| an_overlay_press_zone_receives_the_press_gesture | overlay_focus | popup pointer-down dispatches the press gesture |
| clicking_an_overlay_button_does_not_steal_focus | overlay_focus | a popup clickable does not take focus from the field beside it |
| range_slider_drags_the_thumb_the_press_resolved | range_slider | a real drag moves the nearer thumb only, and the value lands where the inset axis says |
| range_slider_keyboard_moves_the_focused_thumb | range_slider | `k Tab` focuses a thumb, `k Arrow*` moves the focused one, another `k Tab` switches (no press involved) |
| segmented_buttons_pick_and_toggle | segmented_button | a click moves a single-choice selection; a multi-choice item toggles on its own |
| theme_follows_the_windows_own_switch | theme_follow | `px` reads the frame's centre pixel: pinning dark then light changes what was DRAWN, both ways |
| an_open_popup_follows_the_theme | theme_follow | a popup left open across the switch changes too (it composes under a snapshot the declaring tree refreshes) |
| the_window_content_composes_under_the_declared_typography_and_direction | theme_typography | a window declared under RTL + a 32 px type scale: the content mirrors and the headline follows the scale (the publish in `Window::build` is what carries it) |
| bottom_sheet_drag_routing_keeps_the_list_in_charge_of_its_own_scroll | bottom_sheet | expands-first, then the list scrolls; a downward drag scrolls the list back while the sheet stays; at the top it collapses the sheet in two steps (Compose M3's nested-scroll rule, not a bug) |
| a_vertical_drag_over_a_swipe_row_scrolls_the_list | swipe_dismiss | a swipe row inside a scrolling list: the axis decides the owner, so a vertical drag scrolls the list and dismisses nothing |
| a_long_horizontal_drag_dismisses_the_row | swipe_dismiss | a horizontal drag past the 56 px threshold removes the row and `on_dismiss` reports the direction |
| a_short_slow_horizontal_drag_settles_the_row_back | swipe_dismiss | a short, slow drag stays under both thresholds and the row springs back |
| a_disabled_dismiss_direction_leaves_the_row_in_place | swipe_dismiss | `enable_dismiss_from_end_to_start(false)`: that direction is refused, the other still dismisses |
| the_row_that_moves_into_a_dismissed_slot_is_live | swipe_dismiss | after a dismissal the arriving row is live: draggable again, its content at the row's own edge (bounds, not just text) |

### Reading pixels (`px`)

`t` cannot see everything: a theme-derived color is resolved when a node is built, so every `bg(...)` in
the tree prints as `<dynamic>`. The debug server's `px <x> <y>` answers one pixel of the current frame as
text — over the stdin channel `PIXEL:<W>x<H>:<x> <y> <r> <g> <b> <a>`, `…:out-of-frame` or `PIXEL:none`;
over the WebSocket the same string without the `PIXEL:` prefix. It is the line form of the binary `p`
frame, which only travels over the WebSocket. Frame pixels are PHYSICAL (a 320-wide window at 1.5 scale
captures 480) and the color bytes are premultiplied by alpha, and the reply carries `WxH` so a caller that
only knows logical coordinates can scale. The harness wraps it as `UiTest::pixel` / `centre_pixel` (the
centre needs no scale arithmetic) / `wait_centre_luma` (re-reads until the frame moved, since a change
lands on a later frame than the click that caused it). It asks for a fresh capture (`r`) on every read, and
checks the point a reply names — a read that timed out leaves its line in the channel, and taking that for
the next answer would silently read the wrong pixel. No pixel read at all is `None`, never a "black" that
would satisfy a dark-theme assertion.

### Load sensitivity (what the suite tolerates)

Every case drives a real window, so the suite inherits the machine's timing. Measured:

| Machine state | Result |
|---|---|
| idle (32 cores) | 38/38, ~93 s |
| 16 CPU burners (half the cores) | 25/25, ~78 s — that run had 25 cases |
| 40 CPU burners (app 2.4-6x slower) | 23-24/25 — ditto; individual timing-sensitive cases fail |

(The load runs behind these numbers are 40 *processes* on 32 cores; Python threads would not do —
they share one GIL and barely load the machine.)

What the harness does about it:

- `launch` retries the whole spawn (`LAUNCH_ATTEMPTS = 3`, `FIRST_FRAME_TIMEOUT = 20 s` each) and warns
  when a first frame took longer than 3 s, because a saturated machine is the usual explanation for a
  red run. Every interaction retry in the suite uses the same count of 3 (it is a per-helper literal,
  not a shared constant).
- Interactions that the debug path can DROP are retried by the case that needs them: `click_until`,
  `click_tag_and_type_until`, and the burst-driven gesture helpers (a fixed sleep between `d` and `u`
  turns a tap into a long press under load — see the gesture tests).
- The drag/fling cases retry the gesture and require both halves (the scroll moved AND the fling
  advanced) in one attempt.
- What is NOT protected: assertions that depend on a *rate* (fling velocity, animation progress) or on
  a single interaction landing. Under a 40-burner load those can fail even with retries; each failure
  names what did not happen, so a red run there means "the machine was saturated", not "a regression".

### Library behavior snapshots (no window, driving the Composer directly)

| File | Coverage |
|------|------|
| tests/event_flow.rs | State change → incremental recomposition/layout re-measure/remember persistence/skip |
| tests/layout_snapshot.rs | layout assertions (leaf/column/row/padding/fill) |
| tests/render_snapshot.rs | render snapshots (text/rounded rectangles/nesting without crashing) |
