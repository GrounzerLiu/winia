# Debug Server User Guide

The `debug-server` feature provides a runtime debug channel: **injecting input events, reading the layout tree, capturing frame pixels** —
the infrastructure for UI automation testing and interaction troubleshooting. It starts automatically with `run_app!` (from app.rs:
`debug::start_stdin_channel()` / `start_ws_server()`).

## Enabling the Feature

```bash
# Add the feature when running any example / app
cargo run -p winia --example navigation_rail_demo --features debug-server

# Starting port (required for parallel tests / multi-instance), default 9998; tries later ports automatically when occupied
WINIA_DEBUG_PORT=10077 cargo run --features debug-server ...
```

Enabling it opens two channels at once:

| Channel | Address | Use case |
|------|------|---------|
| WebSocket | `ws://127.0.0.1:<actual-port>` | Script-driven (Python + websockets) |
| stdin | Process standard input, one command per line | Manual verification: `echo 'c 190 130' \| ./app` |

## Port Search and Discovery

- `WINIA_DEBUG_PORT` is the starting port, default 9998. When the port is occupied, the server tries +1 through +100 in order; the actual port is printed as
  `[DevTools] WebSocket → ws://localhost:<port>`.
- Once `WINIA_DEBUG_PORT_FILE=/path/to/port` is set, the server writes the actual port to that file as a single decimal line so tools can
  discover it.
- Parallel instances can use different starting ports or different port files without conflicting with each other.
- Android apps cannot receive environment variables via `am start`; host-side tools should parse `localhost:<port>`
  from the logcat `RustStdoutStderr` lines, then run `adb forward`.
- After connecting to any debug port, send `info` to identify the corresponding app. On desktop, `winia dev` injects
  `WINIA_DEBUG_APP_NAME`, `WINIA_DEBUG_APP_VERSION`, `WINIA_DEBUG_APP_ID`, `WINIA_DEBUG_TARGET`;
on Android, `winia dev` writes the same set of information into the app-private `files/winia-debug-info.json`; when the file is absent,
`app`/`id` fall back to the process package name, and `version` may be empty.

## Command Reference

WebSocket text commands (space-separated arguments); stdin follows the same protocol, with responses on stdout (`t` carries the `TREE:` prefix).

| Command | Effect | WS response |
|------|------|--------|
| `c <x> <y>` | Simulates a click (split into down+up internally) | `ok click` |
| `d` / `m` / `u` `<x> <y>` | Pointer down / move / up (gesture and drag sequences) | `ok down/move/up` |
| `k <key...>` | Keyboard event (e.g. `k Return`) | `ok key` |
| `back start <x> <y> [left\|right\|none]` | Injects the start of one predictive back (through the same JNI inbox) | `ok back` |
| `back progress <p> [x] [y]` | Injects one frame of gesture progress (0..1) | `ok back` |
| `back cancel` / `back complete` | Injects cancel / complete | `ok back` |
| `target <window id>` | Later `back` events are delivered only to that window; `0` or unset means the focused window | `ok target` |
| `s <dy>` or `s <dx> <dy>` | Mouse wheel (the two-argument form tests horizontal scrolling) | `ok scroll` |
| `r` | Requests a screenshot: sets a flag and wakes the loop; pixels become available after the next frame renders | `screenshot <W>x<H>` |
| `p` | Returns the pixels of the most recent frame — **binary frame** = 8-byte header (W and H, each u32 LE) + RGBA | binary / `no frame` |
| `t` | Reads the layout tree JSON of all windows | JSON string |
| `info` | Returns the app identification JSON: `app`, `version`, `id`, `target`, `platform`, `arch`, `pid`, `port` | JSON string (stdin: `INFO:` prefix) |
| `info` | Returns the app identification JSON: `app`, `version`, `id`, `target`, `platform`, `arch`, `pid`, `port` | JSON string (stdin: `INFO:` prefix) |
| `px <x> <y>` | one pixel of the current frame as TEXT — `WxH:x y r g b a`, `WxH:out-of-frame` or `none`. The line form of `p`, usable over the stdin channel (a UI test) and easy for a script to parse; the frame must be captured first (`r`). Coordinates are FRAME (physical) pixels — the exception to the note below — and `WxH` comes back with the answer, so a caller that only knows logical coordinates can scale. The four color bytes are RGBA, premultiplied by alpha. The layout tree cannot replace it: a theme-derived color is resolved at build time, so every `bg(...)` prints as `<dynamic>`. | `<W>x<H>:…` (without the `PIXEL:` prefix) |
| `sem` | The SEMANTICS tree of the last rendered frame — role / name / state / bounds per accessible element, once per window: `{"main":[…],"overlays":[{"id":N,"tree":[…]}]}`. Published on every rendered frame while this feature is on, so it says what the frame that just drew declared, not what a later frame will. See `docs/semantics.md`. | JSON string (stdin: `SEMANTICS:` prefix) |
| `fp` | compose+layout passes per frame (ring buffer of 32 entries): `frames=<n> multi=<m> passes=<csv>`. The only channel that can distinguish "2 passes converging within one frame" from "two frames with 1 pass each" — tree queries cannot see this difference (by the time a query is answered, the frame is already gone). Send `fpc` to clear before measuring input. | `FRAME_PASSES:…` |
| `fpc` | Clears the frame-pass record and the frame counter | `ok fpc` |
| `al` | Currently running animations: first line `ANIMATIONS:<n>`, then one `ANIM:` line per animation (state id, spec and its values, from/target, elapsed, velocity). When a value is animating for the wrong reason, without this you can only guess. | `ANIMATIONS:…` |
| `save <path>` | Writes the **already captured** frame (send `r` first) out as a PNG — produced in-process, so fixtures/demos do not have to decode the binary themselves. | `SAVED:<path> <W>x<H>` or `SAVED:error …` |
| `q` | Force-quits the app (a safety fallback for test teardown). **stdin channel only** — a stray message on a socket must not be able to kill a running app. | (process exits) |

All commands in the table above work on both channels, with two exceptions: the **binary frame** of `p` can only be carried over WebSocket
(`px`/`save` on the stdin side), and `q` exists only on stdin.

A predictive-back regression can be driven like this (coordinates are logical pixels):

```text
back start 100 400 left
back progress 0.4 500 400
back cancel            # or back complete
```

A second gesture while closing can also be reproduced: first `back start` + `back complete`, then immediately send another `back start` and
`back progress` — the panel should continue closing instead of being dragged back by the second gesture.

With multiple windows, first `target <window id>` (the window id comes from the `window` field of `t`), then send `back`;
events without a target are still delivered to the focused window. `target` is connection-level state: on stdin it lasts for the whole process,
while each WebSocket connection maintains its own; you must send `target` and then `back` on the same connection.

⚠ **All coordinates are logical pixels** (not physical pixels; under HiDPI physical = logical × scale_factor,
demo screenshot 1350x720 = window 900x480 × 1.5). **Exception: coordinates for `px` and `p` are frame/physical pixels**
(screenshot pixels are physical by nature, and the reply carries `WxH` to make conversion easy).

## Layout Tree JSON

`t` returns all windows and their top-level popups:

```json
[
  {"window": 7408332, "root": [ ...main tree nodes... ]},
  {"window": 7408332, "overlay": 0, "id": 1, "root": [ ...popup nodes... ]}
]
```

- Main entry: `window` = the winit window id, no `overlay` field
- Popup entries (Popup/Dialog/DropdownMenu/ModalRail, etc.): `overlay` = the z-order index
  (0 is the bottommost), `id` = the stable OverlayDesc id. **Replaced as a whole every frame** — once a popup closes,
  its entry disappears automatically, which lets you assert "whether the overlay has really closed" (see the troubleshooting case below)
- With no popups, the output is exactly identical to the old version (compatible with existing parsing scripts)
- The tree updates after every rendered frame (RedrawRequested → build_tree_json); when rendering stops, the tree freezes

### Node Structure

```json
{"pos": [86,48], "size": [48,48], "mod": "size(Fixed(48.0),Fixed(48.0))|bg(<dynamic>)|click",
 "tag": null, "focused": false, "children": [...]}
```

- `mod`: a modifier summary (click/focus/hover/ripple/text(...), pad(...), size(...);
  dynamic closures display `<dynamic>`)
- ⚠ **`pos` is a coordinate relative to the parent node**! To get the absolute screen position you must accumulate along the path from the root to that node:

```python
def walk(node, ox=0.0, oy=0.0, out=None):
    if isinstance(node, list):          # the root itself is an array
        for n in node: walk(n, ox, oy, out)
        return out
    x, y = node.get("pos", [0, 0])
    ax, ay = ox + x, oy + y             # accumulate parent offsets → absolute coordinates
    out.append((ax, ay, node))
    for c in node.get("children", []):
        walk(c, ax, ay, out)
    return out
```

## Screenshot Pixel Format

Binary payload of `p`:

```
[0..4)   width  u32 LE(physical pixels)
[4..8)   height u32 LE
[8..]    pixel RGBA (converted to RGBA8888 when read back, independent of the surface memory order N32/BGRA)
```

Python decoding (read directly as RGBA; do not swap R/B):

```python
w, h = struct.unpack("<II", resp[:8])
img = Image.frombytes("RGBA", (w, h), resp[8:])
img.save("frame.png")
```

## Typical Troubleshooting Workflow

Take "ModalWideNavigationRail leaves scrim residue after closing" as the worked example (tools/ws_modal_seq.py,
field debugging in 2026-08 located the cause: a missing reactive dependency on `visible` kept the overlay from ever being removed; that component has since been removed,
but the troubleshooting methodology still applies to every overlay-based floating component):

1. Start the demo (with the feature + a dedicated port) and connect over WS with retries
2. Use `t` to find the target text node → accumulate offsets to absolute coordinates → click with `d`+`u`
3. **Assert state via tree-entry existence**: open → an overlay entry exists; closed → the entry should disappear
4. Derive visual quantities from pixels: blank-area baseline color vs current color ratio = scrim alpha
   (measured 0.625 when open = built-in modal scrim 0.431 + component scrim 0.32 composited)
5. Sample a timeline (one t+p round every ~150ms) to distinguish "slow convergence" from "permanently stuck"

### Lessons Learned (Pitfalls Hit)

- **`p` has data only after a screenshot request** — pure `p` polling returns a stale frame or `no frame`
- **`r` wakes the event loop** (wake + request_redraw), which perturbs timing when observing animation cadence;
`t` does not. Use `t` to judge "stuck", and `r`+`p` to watch the picture
- On Windows, before recompiling run `taskkill //F //IM <demo>.exe` — a leftover process locks the exe and causes
a link failure (exit 1104); what runs then is the **old binary**, and all conclusions are void
- Forgetting to accumulate the parent chain for tree pos → the click lands nowhere with no error (it hits the wrong component)
- `WINIA_RECOMPOSE_TRACE=1` prints a per-frame recomposition decision log (to stderr); combine it with a timeline to locate
"after which frame recomposition stops"

## Test Integration

```bash
cargo test --test ui_test --features debug-server
```

- Parallel isolation: set a different `WINIA_DEBUG_PORT` for each test instance
- Send `q` at teardown to force exit (a safety fallback beyond the normal shutdown path)
- For stdin tree assertions, filter stdout by the `TREE:` prefix (other output may pollute the pipe)

## Ready-Made Driver Scripts

The `tools/` directory is not tracked in version control (local workspace tools); the following are local scripts commonly used by the repo developers,
and after cloning you must implement them yourself against the protocol above (the core patterns are already given above):

| Script | Purpose |
|------|------|
| ws_drive.py | General purpose: start → connect WS → grab tree → click |
| ws_screenshot_png.py | Save before/after screenshots as PNG for comparison |
| ws_modal_debug.py | Modal open/close state machine assertions (overlay tree entries) |
| ws_modal_seq.py | Per-frame timeline (alpha evolution + overlay existence) |

