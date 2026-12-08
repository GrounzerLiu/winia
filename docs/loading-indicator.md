# Loading Indicator (M3 Expressive)

> Status: implemented (branch `feat/loading-indicator`).
> M3 spec: https://m3.material.io/components/loading-indicator/specs
> Legacy reference: `D:\\winia\\winia\\src\\ui\\widget\\loading_indicator.rs` (v1 implementation)
> Prerequisite infrastructure: the `material-shapes` crate (RoundedPolygon / Morph / MaterialShapes, already copied into the workspace)

## 1. Positioning

- The Loading indicator is a new **M3 Expressive** component: it expresses "short waits (<5s)" through Morph
  animations between 7 Material 3 shapes, replacing the indeterminate circular progress indicator.
- Difference from the Progress Indicator: it **cannot** transition from indeterminate to determinate and does not express progress.

## 2. API surface

```rust
// Uncontained (the default) — no container, the indicator is Primary
LoadingIndicator::new().build(ctx);

// Container configuration — a PrimaryContainer round container, an OnPrimaryContainer indicator
LoadingIndicator::new().contained(true).build(ctx);

// Overrides
LoadingIndicator::new()
    .contained(true)
    .indicator_color(color)
    .container_color(color)
    .container_shape(Shape::rounded(12.0))
    .modifier(Modifier::new().size(96.0, 96.0))
    .build(ctx);
```

### Defaults

| | Uncontained | Container |
| --- | --- | --- |
| indicator color | Primary | OnPrimaryContainer |
| container color | Transparent (not painted) | PrimaryContainer |
| container shape | Circle | Circle |
| container size | 48×48dp | 48×48dp |
| active indicator size | 38dp | 38dp |
| shapes | 7 M3 shapes | same |

### Colours

The token table (`LoadingIndicatorTokens.kt:24-27`) is what the component resolves:

- `ActiveIndicatorColor` = Primary — the uncontained indicator
- `ContainedActiveColor` = OnPrimaryContainer — the contained indicator
- `ContainedContainerColor` = PrimaryContainer — the contained container

The M3 spec artwork draws the contained form as a Primary indicator over a SecondaryContainer, and winia
followed that artwork until now: `.contained(true)` used to resolve to Primary + SecondaryContainer. It
follows the tokens from here, so the defaults agree with what Compose's `LoadingIndicatorDefaults`
actually resolves. Either colour can still be overridden — for instance back to the artwork pairing:

```rust
LoadingIndicator::new()
    .contained(true)
    .indicator_color(theme.primary)
    .container_color(theme.secondary_container)
    .build(ctx);
```

## 3. Animation implementation

- **Morph sequence**: `SoftBurst → Cookie9Sided → Pentagon → Pill → Sunny → Cookie4Sided → Oval`,
  looping back from the last to the first. Each cycle runs progress 0→1 with Spring(bouncy 0.6 / stiffness 1500), about 650ms per cycle.
- **Stepped rotation**: after each shape switch the rotation target gains an extra +90° (quarter rotation).
- **Global rotation**: 360° / 4666ms linear infinite loop (`InfiniteRepeatableSpec::restart_tween`).
- Drawing: `LoadingIndicatorNode` named draw node (migrated per exp/wavy-node, formerly an anonymous `.draw` closure,
  `pub(crate)`): `Morph.to_path(progress)` → `progress_path` scaled to the active indicator size and centered →
  rotated around the container center. The 4 animated values (morph_progress/index/rotation_target/global_rotation)
  are peeked and stay out of the key; the static parameters (contained/shape/the two colours) all go into the key.

## 4. Code locations

- Component: `winia/src/components/loading_indicator.rs`
- Exports: `winia::components::LoadingIndicator` + `winia::prelude::*`
- Example: `winia/examples/loading_indicator_demo.rs`
- Dependency: `material-shapes` (workspace member, feature `shape_util`)

## 5. Testing

```bash
cargo test -p winia --lib loading_indicator
cargo run -p winia --example loading_indicator_demo
```

- Unit: default uncontained/Container colour resolution, the 7 Morphs, scale factors, `progress_path` centering.
- Pixel: uncontained draws only Primary and no container; Container draws both the SecondaryContainer container and the Primary indicator.
- DrawNode migration: full node_key coverage (animated values excluded from the key), dual-path pixel comparison (first-frame deterministic values byte for byte).
