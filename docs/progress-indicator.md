# Progress Indicator component (material3-aligned)

> Branch: `progress-indicator` (branched from v2)
> Counterpart: material3 `LinearProgressIndicator` / `CircularProgressIndicator`
> (Compose androidx-main ProgressIndicator.kt + M3 token v0_7_0)
> M3 spec: https://m3.material.io/components/progress-indicators/specs

## 1. API

```rust
// Linear —— determinate
LinearProgressIndicator::new(progress: f32)     // counterpart: LinearProgressIndicator(progress, ...)
    .color(Color)                                // counterpart: color (default Primary)
    .track_color(Color)                          // counterpart: trackColor (default SecondaryContainer)
    .stroke_cap(ProgressIndicatorStrokeCap)      // counterpart: strokeCap (default Round)
    .gap_size(f32)                               // counterpart: gapSize (default 4dp — TrackActiveSpace)
    .draw_stop_indicator(bool)                   // counterpart: drawStopIndicator (default true)
    .modifier(Modifier)
    .build(ctx);

// Linear — indeterminate (infinite dual-line animation, ignores progress)
LinearProgressIndicator::indeterminate()
    .color(...).track_color(...)...
    .build(ctx);

// Circular —— determinate
CircularProgressIndicator::new(progress: f32)   // counterpart: CircularProgressIndicator(progress, ...)
    .color(Color)
    .track_color(Color)
    .stroke_width(f32)                           // counterpart: strokeWidth (default 4dp — TrackThickness)
    .stroke_cap(ProgressIndicatorStrokeCap)
    .gap_size(f32)
    .modifier(Modifier)
    .build(ctx);

// Circular — indeterminate (rotation + progress breathing, no track)
CircularProgressIndicator::indeterminate()...

// determinate progress transition animation spec (Spring without bounce + very low stiffness, threshold 1/1000)
let animated = ctx.animate_float_as_state(target, ProgressIndicatorDefaults::progress_animation_spec());
```

## 2. Design notes (alignment items)

### 2.1 Shape and dimensions

| Item | Linear | Circular |
| --- | --- | --- |
| Default size | 240×4dp (`LinearIndicatorWidth/Height`) | 40×40dp (`Size`) |
| Stroke width | = component height (strokeWidth = size.height) | 4dp (`TrackThickness`) |
| Cap | Round (`LinearStrokeCap`) | Round (`CircularDeterminateStrokeCap`) |
| Indicator/track gap | 4dp (`TrackActiveSpace`) | 4dp (`TrackActiveSpace`) |
| stop indicator | 4dp dot at the end (`StopSize`, ≤6dp from the end `StopIndicatorTrailingSpace`) | — |

### 2.2 Colors (`ProgressIndicatorTokens`)

- **Indicator** (ActiveIndicatorColor): Primary
- **Track** (TrackColor): SecondaryContainer
- **stop indicator** (StopColor): Primary (same color as the indicator)
- indeterminate circular has no track (`circularIndeterminateTrackColor = Transparent`)

### 2.3 Geometry details

- **Round cap gap**: visual gap = `gap + strokeWidth` (each end cap extends by half its width) —
  `adjustedGapSize = if (cap == Butt || height > width) gap else gap + strokeWidth`;
  The degenerate condition `height > width` matches Compose.
- **Linear track start**: `progress + min(progress, gapFraction)` — when progress is small the gap shrinks,
  avoiding indicator/track overlap at the start.
- **Linear stop indicator**: `stopSize = min(4dp, height)`,
  `stopOffset = min((height - stopSize)/2, 6dp)`, center at `(w - stopSize/2 - offset, h/2)`;
  drawn as a square when the cap is Butt.
- **Circular arc**: bounding box inset by `strokeWidth/2` (the stroke centerline lies on the diameter);
  `startAngle = 270°` (12 o'clock direction), sweeping clockwise over `progress × 360°`;
  track start = `startAngle + sweep + min(sweep, gapSweep)`,
  track sweep = `360 - sweep - 2 × min(sweep, gapSweep)` — gap angles are converted from arc length/circumference.

### 2.4 Indeterminate animation (counterpart of Compose infinite keyframes)

**Linear** (period 1750ms, `LinearAnimationDuration`):

| Line | delay | duration | easing |
| --- | --- | --- | --- |
| first line head | 0ms | 1000ms | EmphasizedAccelerate (0.3, 0, 0.8, 0.15) |
| first line tail | 250ms | 1000ms | same as above |
| second line head | 650ms | 850ms | same as above |
| second line tail | 900ms | 850ms | same as above |

Draw order (same as Compose): track before line1 → line1 → track between the two lines → line2 → track after line2;
Each segment opens/closes by the `head/tail` fractions.

**Circular** (period 6000ms):

| Animation | spec | easing |
| --- | --- | --- |
| Global rotation | 0→1080° linear tween | Linear |
| Additional rotation | 90° stepped keyframes (300ms to 90°, hold until 1500ms, then animate+hold every 300ms until reaching 360° at 4800ms) | **all Linear** — a Compose `using` belongs to the segment start frame; `90f at 300 using Decelerate` only applies to the hold segment [300,1500] (value unchanged, zero visual effect); 0ms is an implicitly injected frame (LinearEasing), so all animation segments are effectively fully linear |
| Progress breathing | 0.1→0.87→0.1 keyframes (peak at 3000ms) | rising segment Linear (0ms implicit frame); falling segment Standard (0.2, 0, 0, 1) (`0.87 at 3000 using Standard`) |

Draw: after `rotate(global + additional)`, draw the `0°→sweep` arc (same as Compose).

## 3. Architecture notes

- Drawing goes through 4 named `DrawNode`s (exp/progress-node migration, formerly `.draw` anonymous closures):
  `LinearDeterminateNode` / `LinearIndeterminateNode` /
  `CircularDeterminateNode` / `CircularIndeterminateNode`
  (`pub(crate)` — third parties should copy the shape into their own custom types instead of reusing);
  no interaction/focus (progress indicators are not interactive).
- `node_key` rule: all static visual parameters go into the key (color/cap/gap/stroke/progress/draw_stop);
  infinite animation values (linear fh/ft/sh/st, circular global/additional/progress_anim)
  are read directly via `peek` at render time and excluded from the key — redraw is driven by the animation engine's per-frame `request_redraw`,
  unrelated to Skip (`linear_indeterminate_node_skips_on_animation_frames` regression).
- Animation: `ctx.remember_infinite_transition()` + `InfiniteRepeatableSpec::restart_keyframes(...)`
  — new framework capability added for this component: infinite animation supports keyframes curves (including per-segment easing),
  counterpart of Compose `infiniteRepeatable(keyframes{...})`; automatic dispose when removed from composition.
- Default sizes are `Modifier::size(240, 4)` / `(40, 40)`; user `.modifier()` can override (e.g. `.fill_max_width()`).

## 4. Differences from Compose

- winia has no Dp type involved in drawing: default sizes/gap are plain dp numbers (1x scale), same in this document.
- `ProgressIndicatorStrokeCap` is a component-private enum (Butt/Round); the full skia Cap is not exposed.
- No wavy variant — that Compose branch is not yet implemented (tokens already reserve WaveSize etc.).
- No accessibility progressBarRangeInfo (not covered by winia's semantics system).

## 5. Running and testing

```bash
cargo run -p winia --example progress_indicator_demo        # interactive demo
cargo run -p winia --example progress_indicator_demo --features debug-server  # debugging
cargo test -p winia --lib progress_indicator                # unit + pixel tests
```

Test coverage: gap/stop geometry conversion, animation spec values (aligned with Compose keyframes),
default color resolution, Linear/Circular determinate pixel rendering, indeterminate without track,
height>width degenerate Butt, infinite animation registration/cleanup;
DrawNode migration: full node_key coverage (including determinate progress in the key /
indeterminate animation values excluded from the key), dual-path pixel comparison (node vs old closure, byte-for-byte),
infinite animation frame Skip+peek probe.
