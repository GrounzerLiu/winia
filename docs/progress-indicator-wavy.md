# Wavy Progress Indicator Implementation Notes

> Status: **Implemented (branch `progress-indicator-wavy`)**. The Compose sources have been read in full and archived in
> `.reasonix/compose_wavy_ref/`.
> Branch plan: `progress-indicator-wavy` (branched from v2).
> Prerequisite: the Morph/RoundedPolygon infrastructure has landed in the workspace via the `material-shapes` crate
> (see [docs/loading-indicator.md](loading-indicator.md)); reuse it directly during implementation.
> Implementation: `winia/src/components/wavy_progress_indicator.rs`; demo:
> `winia/examples/wavy_progress_indicator_demo.rs`.

## 1. Background and Positioning

- Wavy is an **M3 Expressive (experimental extension)** progress indicator variant: the classic M3 config table marks it
  `--` (not provided), while M3 Expressive marks it Available (m3.material.io/components/progress-indicators/specs).
- Implemented in Compose (androidx-main, 2025): the public API lives in `WavyProgressIndicator.kt`,
  with core drawing in `internal/LinearWavyProgressModifiers.kt` + `internal/CircularWavyProgressModifiers.kt`.
- Shares the token system with the flat variant; extra tokens (already reserved):
  - Linear: `ActiveWaveAmplitude 3dp`, `ActiveWaveWavelength 40dp`,
    `IndeterminateActiveWaveWavelength 20dp`, `WaveHeight 10dp`
  - Circular: `ActiveWaveAmplitude 1.6dp`, `ActiveWaveWavelength 15dp`, `WaveSize 48dp`
- Spec definition (original text): *Wavy indicators use amplitude and wavelength to determine the shape of
  the wave. Amplitude measures from the center of the resting position to the center of the
  peak. Wavelength measures the distance between two adjacent peaks. Height is the overall
  container height.*

## 2. API Surface (Aligned with Compose WavyProgressIndicator.kt)

```kotlin
// Linear — determinate
LinearWavyProgressIndicator(
    progress: () -> Float,

    modifier: Modifier = Modifier,
    color = Defaults.indicatorColor,        // Primary
    trackColor = Defaults.trackColor,       // SecondaryContainer
    stroke = linearIndicatorStroke,         // Stroke(4dp, Round) — ActiveThickness
    trackStroke = linearTrackStroke,        // Stroke(4dp, Round) — TrackThickness
    gapSize = 4.dp,                         // LinearIndicatorTrackGapSize = TrackActiveSpace
    stopSize = 4.dp,                        // LinearTrackStopIndicatorSize = StopSize
    amplitude: (progress) -> Float = Defaults.indicatorAmplitude,
    wavelength: Dp = 40.dp,                 // LinearDeterminateWavelength = ActiveWaveWavelength
    waveSpeed: Dp = wavelength,             // default = wavelength (moves one wavelength per second)
)

// Linear — indeterminate (no progress/stopSize; amplitude is a fixed Float, default 1f)
LinearWavyProgressIndicator(
    modifier, color, trackColor, stroke, trackStroke, gapSize,
    amplitude: Float = 1f,
    wavelength: Dp = 20.dp,                 // LinearIndeterminateWavelength
    waveSpeed: Dp = wavelength,
)

// Circular — determinate (no stopSize; container 48dp = WaveSize)
CircularWavyProgressIndicator(
    progress, modifier, color, trackColor, stroke, trackStroke, gapSize,
    amplitude: (progress) -> Float = Defaults.indicatorAmplitude,
    wavelength: Dp = 15.dp,                 // CircularWavelength = ActiveWaveWavelength
    waveSpeed: Dp = wavelength,
)

// Circular — indeterminate (amplitude fixed Float = 1f, wavelength 15dp)
// container 48dp (CircularContainerSize = WaveSize); indeterminate wraps Spacer in a Box
// (progressSemantics is separated from drawing — TalkBack noise issue b/347736702; winia can simplify this)
```

### Defaults (WavyProgressIndicatorDefaults)

| Item | Value | Notes |
| --- | --- | --- |
| ProgressAnimationSpec | `tween(DurationLong2, LinearEasing)` | ⚠ differs from the flat variant! flat uses Spring, wavy uses a linear tween |
| indicatorColor / trackColor | Primary / SecondaryContainer | same as flat |
| linearIndicatorStroke | Stroke(ActiveThickness 4dp, Round) | |
| linearTrackStroke / circularTrackStroke | Stroke(TrackThickness 4dp, Round) | |
| circularIndicatorStroke | Stroke(ActiveThickness 4dp, Round) | |
| LinearDeterminateWavelength | 40dp | ActiveWaveWavelength |
| LinearIndeterminateWavelength | 20dp | IndeterminateActiveWaveWavelength |
| LinearContainerHeight / Width | 10dp / 240dp | WaveHeight / spec width |
| CircularContainerSize | 48dp | WaveSize |
| LinearTrackStopIndicatorSize | 4dp | StopSize |
| indicatorAmplitude | `progress<=0.1 or >=0.95 → 0f, otherwise 1f` | degrades to a straight line at both ends |
| Increasing/DecreasingAmplitudeAnimationSpec | tween(DurationLong2, Standard) / tween(DurationLong2, EmphasizedAccelerate) | amplitude transitions |

### winia API (builder style, naming close to Compose)

```rust
// Linear determinate
LinearWavyProgressIndicator::new(0.5)
    .color(my_color)
    .track_color(my_track)
    .stroke_width(4.0)          // active thickness
    .track_stroke_width(4.0)    // track thickness
    .gap_size(4.0)
    .stop_size(4.0)
    .amplitude_fn(|p| if p <= 0.1 || p >= 0.95 { 0.0 } else { 1.0 })
    .wavelength(40.0)
    .wave_speed(40.0)           // default = wavelength
    .build(ctx);

// Linear indeterminate (amplitude is a fixed Float)
LinearWavyProgressIndicator::indeterminate()
    .amplitude(1.0)
    .wavelength(20.0)
    .build(ctx);

// Circular determinate / indeterminate
CircularWavyProgressIndicator::new(0.5)
    .amplitude_fn(|_| 1.0)
    .build(ctx);
CircularWavyProgressIndicator::indeterminate().build(ctx);
```

## 3. Linear Core Drawing (internal/LinearWavyProgressModifiers.kt)

Architecture: `DelegatingNode` + `CacheDrawModifierNode`, with a `LinearProgressDrawingCache` draw cache
(wave paths/PathMeasure cached by size/wavelength/amplitude to avoid per-frame rebuilds). winia counterparts:
`Modifier::draw()` closure + `LinearShapesCache` (full-wave path/length cache) and
`CircularShapesCache` (RoundedPolygon + `Morph::morph_match` cache).

### 3.1 Full-Wave Path Construction (updateFullPaths)

```kotlin
// stroke cap reserved width: max(stroke.width/2, trackStroke.width/2)
// (0 when both ends are Butt or height>width — same degenerate condition as flat)
currentStrokeCapWidth = if (stroke.cap==Butt && trackStroke.cap==Butt || height>width) 0
                       else max(stroke.width/2, trackStroke.width/2)

fullProgressPath.moveTo(0f, 0f)
if (amplitude == 0f) {
    fullProgressPath.lineTo(width, 0f)          // flat → straight line
} else {
    // quadratic Bezier wave: alternate up/down per half-wavelength
    val halfWavelengthPx = wavelength / 2f
    var anchorX = halfWavelengthPx
    var controlX = halfWavelengthPx / 2f
    var controlY = height - stroke.width        // full-height control point
    val widthWithExtraPhase = width + wavelength * 2  // draw two extra wavelengths for scrolling
    while (anchorX <= widthWithExtraPhase) {
        fullProgressPath.quadraticTo(controlX, controlY, anchorX, 0f)
        anchorX += halfWavelengthPx
        controlX += halfWavelengthPx
        controlY *= -1f                          // alternate up/down
    }
}
fullProgressPath.translate(0f, height / 2f)    // center vertically
pathMeasure.setPath(fullProgressPath)
progressPathScale = pathMeasure.length / pathBounds.width
// ⚠ the quadratic Bezier peak = half the control point height (a quadratic property); the comments state it explicitly:
// full-height control point → the actual peak is (height - strokeWidth) / 2
```

### 3.2 Segmenting by progress (updateDrawPaths)

```kotlin
// progressFractions: determinate [0, progress]; indeterminate [tail1, head1, tail2, head2]
val barTail = startFraction * width
val barHead = endFraction * width

// first segment: the gap shrinks at small progress (same adaptation as flat)
adjustedTrackGapSize = if (barHead < capWidth) 0
                       else min(barHead - capWidth, gapSize)

// clamp endpoints to reserve cap space
adjustedBarHead = barHead.coerceIn(capWidth, width - capWidth)
adjustedBarTail = barTail.coerceIn(capWidth, width - capWidth)

if (abs(endFraction - startFraction) > 0) {
    val waveShift = if (amplitude != 0f) waveOffset * wavelength else 0f
    pathMeasure.getSegment(
        startDistance = (adjustedBarTail + waveShift) * progressPathScale,
        stopDistance  = (adjustedBarHead + waveShift) * progressPathScale,
        destination  = progressPathToDraw,
    )
    // translate back to the original position + scale Y by amplitude (full path → target amplitude)
    progressPathToDraw.transform(Matrix {
        translate(if (waveShift > 0) -waveShift else 0, (1 - amplitude) * halfHeight)
        if (amplitude != 1f) scale(y = amplitude)
    })
}
```

### 3.3 Track Drawing (right-to-left + gap)

```kotlin
// the track starts at the right end (nextEndTrackOffset = width - capWidth), leaving a gap between progress segments:
val adaptiveTrackSpacing = if (activeIndicatorVisible)
                               adjustedTrackGapSize + capWidth * 2
                           else adjustedTrackGapSize
// to the right of each progress segment: draw the track up to (barHead + spacing), then skip the progress segment and continue leftward
// finally fill to capWidth at the far left
```

### 3.4 Stop Indicator (drawStopIndicator)

```kotlin
stopIndicatorSize = min(trackStroke.width, stopSize)
indicatorX = width - stopSize - (stopSize == trackStroke.width ? 0 : trackStroke.width/4)
progressX = width * progressEnd + horizontalInsets  // horizontalInsets = capWidth
// the stop shrinks to zero as progress nears the end (Compose comment: constant until near end, then shrinks)
if (indicatorX <= progressX) {
    stopIndicatorSize = max(0f, stopIndicatorSize - (progressX - indicatorX))
    indicatorX = progressX
}
// Round cap → drawCircle; Butt → drawRect
```

### 3.5 waveOffset Scrolling Animation (updateOffsetAnimation)

```kotlin
// runs only when waveSpeed > 0 and wavelength > 0
val durationMillis = ((wavelength / waveSpeed) * 1000).roundToInt().coerceAtLeast(50)
val startValue = waveOffset.floatValue
Animatable(startValue).animateTo(startValue + 1f,
    infiniteRepeatable(tween(durationMillis, LinearEasing), RepeatMode.Restart)
) { waveOffset.floatValue = value % 1f }
// semantics: default waveSpeed = wavelength → one wavelength per second
```

### 3.6 Amplitude Transition (updateAmplitudeAnimation)

```kotlin
// determinate: amplitude is a function of progress and transitions smoothly on change
if (target changed && animation not running) {
    amplitudeAnimatable.animateTo(target,
        if (current value < target) IncreasingAmplitudeAnimationSpec  // tween(Long2, Standard)
        else                DecreasingAmplitudeAnimationSpec  // tween(Long2, EmphasizedAccelerate)
    )
}
```

### 3.7 indeterminate (reuses the flat animations)

- The 4 head/tail infinite animations **fully reuse the flat** `linearIndeterminate*AnimationSpec`
  (1750ms cycle, delays 0/250/650/900ms, EmphasizedAccelerate) — already implemented in the previous round ✓
- progressFractions = [firstTail, firstHead, secondTail, secondHead]
- amplitude is a fixed parameter (default 1f); there is no amplitude function

## 4. Circular Core Drawing (internal/CircularWavyProgressModifiers.kt)

### 4.1 Shape Model: Circle ↔ Star Polygon Morph (key point!)

```kotlin
// CircularShapes.update(size, wavelength, strokeWidth, requiresMorph)
val r = size.minDimension / 2 - strokeWidth / 2
val numVertices = max(5, round(2 * PI * r / wavelength))   // one vertex per wavelength

trackPolygon = RoundedPolygon.circle(numVertices).normalized()
activeIndicatorPolygon = RoundedPolygon.star(
    numVerticesPerRadius = numVertices,
    innerRadius = 0.75f,                                   // valley radius = 0.75R
    rounding = CornerRounding(radius = 0.35f, smoothing = 0.4f),   // peak rounding
    innerRounding = CornerRounding(radius = 0.5f),                  // valley rounding
).normalized()

// create the Morph when an amplitude transition is needed:
activeIndicatorMorph = Morph(start = trackPolygon, end = activeIndicatorPolygon)
```

### 4.2 Draw Path Selection (getProgressPath)

```kotlin
// amplitude ∈ [0,1]: Morph.toPath(progress = amplitude)
//   → 0 = pure circle (track), 1 = full star
// without a Morph (a transition was never needed): amplitude==1 → star path; otherwise circle path
// the track is always the circle path (same vertex count → smooth morph)
```

### 4.3 Scrolling (startOffsetAnimation + updateDrawPaths)

```kotlin
// durationMillis = (wavelength / waveSpeed) * 1000 * vertexCount  // one vertex per wavelength
// waveOffset 0→1 infinite animation (same pattern as Linear)

// the path repeats for two loops (supportMotion=true → repeatPath) to ease offset-based segment extraction:
progressPathMeasure.setPath(fullProgressPath, forceClosed = true)
progressPathLength = if (enableProgressMotion) length / 2 else length

// segment extraction:
val startStopShift = waveOffset * progressPathLength
progressPathMeasure.getSegment(pStart + shift, pStop + shift, progressPathToDraw)

// then rotate the whole path around the center to compensate:
val offsetAngle = waveOffset * 360 % 360
progressPathToDraw.translate(-center).transform(rotateZ(-offsetAngle)).translate(center)
```

### 4.4 Track Segment (same gap semantics as flat)

```kotlin
val trackGapSize = min(pStop, gapSize)
val horizontalInsets = min(pStop, capWidth)
val trackSpacing = horizontalInsets * 2 + trackGapSize
trackPathMeasure.getSegment(endProgress * trackPathLength + trackSpacing,
                             trackPathLength - trackSpacing, trackPathToDraw)
```

### 4.5 Normalization and Scaling (processPath)

```kotlin
// RoundedPolygon normalizes to a (0.5, 0.5) center → the path first scales by (width-stroke.width, height-stroke.width)
// then translates to the container center (scaleMatrix cache reused)
```

## 5. winia Porting Plan

### 5.1 Infrastructure Inventory

| Dependency | winia Status | Notes |
| --- | --- | --- |
| Quadratic Bezier Path | ✓ skia `Path::quad_to` | directly usable |
| PathMeasure segmentation | ✓ skia `PathMeasure` | `getSegment` semantics aligned |
| Infinite scrolling animation | ✓ `InfiniteRepeatableSpec::restart_tween` (added last round) | waveOffset 0→1 loop |
| Amplitude transition | ✓ `ctx.animate_float_as_state` + TweenSpec | Standard/EmphasizedAccelerate already have CubicBezier |
| Cache (avoid per-frame wave path rebuilds) | needs adding | cache by (size, wavelength, amplitude) inside the draw closure |
| RoundedPolygon (circle/star/normalization) | ✗ none | needs porting (prerequisite for Morph) |
| Morph (circle↔star interpolation + repeatPath + rotate pivot) | ✗ none | **the author already ported it on another machine** — reuse that implementation |
| CornerRounding (radius + smoothing) | ✗ none | companion of Morph |

### 5.2 Suggested Breakdown

1. **Phase A: Linear wavy** (no Morph dependency) — Bezier wave + PathMeasure + existing animation infrastructure,
   fully aligned with the official sources. Covers determinate/indeterminate, amplitude functions, stop indicator, and gap semantics.
2. **Phase B: Morph/RoundedPolygon infrastructure** — land the author's existing port into winia (skia path conversion:
   polygon → Path, with rounded corners between vertices approximated by arcs/Beziers).
3. **Phase C: Circular wavy** — implement circle↔star + scrolling rotation on top of Morph.

### 5.3 Suggested Component Structure (mirrors the existing progress_indicator.rs)

```rust
// winia/src/components/wavy_progress_indicator.rs (or merged into progress_indicator.rs)
pub struct LinearWavyProgressIndicator {
    progress: f32,
    indeterminate: bool,
    modifier, color, track_color,
    stroke_width: f32,      // ActiveThickness 4dp
    track_stroke_width: f32, // TrackThickness 4dp
    gap_size: f32,
    stop_size: f32,
    amplitude: closure or enum (default indicatorAmplitude semantics),
    wavelength: f32,        // default 40 / 20
    wave_speed: f32,        // default = wavelength
}
// draw closure: full-wave path (cached by wavelength) → PathMeasure segmentation → amplitude scaling → track → stop
// waveOffset: remember_infinite_transition + restart_tween
```

## 6. Testing Focus

- Wave geometry: quadraticTo anchor/control point positions; assert peak height = (h - strokeWidth)/2
- PathMeasure segmentation: startDistance/stopDistance match the Compose formulas for a given waveOffset
- progressPathScale: correct scaling when the wave path length/width > 1
- Amplitude transition: spec selection when switching 0↔1 (increasing Standard / decreasing EmphasizedAccelerate)
- Stop indicator shrink: size decreases monotonically to 0 as progress nears 1
- Pixel tests: amplitude=0 must look identical to flat (regression anchor)
- Circular: numVertices = max(5, round(2πr/λ)); amplitude=0 → pure circle (compare with flat)
- Cache invalidation: wavelength/size/amplitude changes trigger rebuilds
- DrawNode migration (exp/wavy-node): 4 named nodes (Linear/Circular × determinate/
  indeterminate, `pub(crate)`) + LoadingIndicatorNode; node_key takes only static parameters
  (infinite animation values/amplitude_state peeks are excluded from the key; amplitude_token is included;
  the path cache Arc<Mutex> is excluded from the key, with a hand-written Debug); dual-path pixel comparison byte-by-byte.

## 7. TODO (Author Notes)

- [x] Morph/RoundedPolygon port copied into the workspace (`material-shapes` crate, see loading-indicator)
- [x] Phase A: Linear wavy (branch `progress-indicator-wavy`)
- [x] Phase B: Morph infrastructure landed (`material-shapes` is in the workspace)
- [x] Phase C: Circular wavy
- [x] demo + docs + tests (`wavy_progress_indicator_demo.rs` + 14 unit tests)
- [x] review issue fixes (wave animation start/stop on demand, Linear/Circular path/Morph caches, lock recovery, amplitude token tracking)
- [x] Circular phase stability: Morph intermediate frames and amplitude=1 both go through Morph to avoid peak-angle jumps
- [x] removed the race tests that depended on the global `is_animating()` (they pollute each other under parallelism)
- [x] review → merge to v2 (accepted)

## 8. References

- Compose sources (androidx-main, archived under `.reasonix/compose_wavy_ref/`):
  - `WavyProgressIndicator.kt` (504 lines)
  - `internal/LinearWavyProgressModifiers.kt` (1145 lines)
  - `internal/CircularWavyProgressModifiers.kt` (1408 lines)
- M3 spec: https://m3.material.io/components/progress-indicators/specs
- Key difference: wavy's ProgressAnimationSpec is **a linear tween** (flat uses Spring)
