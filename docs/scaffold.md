# Scaffold

`Scaffold` is Winia's page layout skeleton, responsible for organizing the top bar, bottom bar, content area, SnackbarHost, and Floating Action Button (FAB) overlay.

## API

```rust
Scaffold::new(|ctx, padding| {
    Column::new()
        .modifier(
            Modifier::new()
                .fill_max_size()
                .padding_sides(padding.start, padding.top, padding.end, padding.bottom)
                .padding(24.0),
        )
        .build(ctx, |ctx| {
            Text::new("Content").build(ctx);
        });
})
.top_bar(|ctx| {
    TopAppBar::new(|ctx| Text::new("Title").build(ctx)).build(ctx);
})
.bottom_bar(|ctx| {
    // any bottom bar content
})
.snackbar_host(|ctx| {
    SnackbarHost::new(snackbar_state.clone()).build(ctx);
})
.floating_action_button(|ctx| {
    FloatingActionButton::new().build(ctx, |ctx| {
        Icon::svg_path("M19 13h-6v6h-2v-6H5v-2h6V5h2v6h6v2z").build(ctx);
    });
})
.content_padding(ScaffoldContentPadding::new(0.0, 0.0, 0.0, 0.0))
.content_window_insets(Insets::ZERO)
.fab_position(ScaffoldFabPosition::End)
.build(ctx);
```

The `ScaffoldContentPadding` received by `content` is Compose's `PaddingValues`: the content root node must apply it itself.

`content_window_insets` defaults to `ScaffoldDefaults::content_window_insets()`, which is the current window's system bars. Pass `Insets::ZERO` when you need to handle insets yourself.

## Layout rules

`Scaffold` measures and places with five stable slots:

```text
Scaffold
├── top_bar
├── bottom_bar
├── content
├── floating_action_button
└── snackbar_host
```

- The top bar goes at the top and the bottom bar at the bottom; each bar handles system insets itself, matching Compose.
- Content is measured at full size and placed at `(0, 0)`; it avoids the bars and system insets itself via `ScaffoldContentPadding`.
- How `content` padding is computed:
  - `top`: the top bar height when a top bar exists, otherwise the top system inset.
  - `bottom`: the bottom bar height when a bottom bar exists, otherwise the bottom system inset.
  - `start` / `end`: always from the system insets.
  - `.content_padding(...)` is an extra explicit inset added on top of the values above.
- Content padding is written into `State` during layout, and content recomposes on the next frame with the real bar heights.
- The snackbar host sits above the bottom bar (or the bottom system inset) and above the FAB, horizontally centered.
- The FAB is an overlay and does not shrink the content.
- The default FAB position is logical `BottomEnd`, keeping spacing from the bottom bar (or the bottom system inset), the extra bottom inset, and the 16dp edge margin.
- Under RTL, `BottomEnd` mirrors to the left automatically; `ScaffoldFabPosition::Center` is horizontally centered.

`Scaffold` naturally uses the TopAppBar's dynamic height, so when a Medium/Large TopAppBar collapses, the content's `padding.top` updates with its actual height.

## Current boundaries

Not yet implemented:

- Snackbar queue (currently SnackbarHost manages a single snackbar display itself)
- Drawer
- Nested-scroll delta consumption coordination between TopAppBar and content
- The first frame of content composes with default padding and recomposes once after layout measures the bar heights; real Compose subcomposes inside measure and has no such frame.

## Deferred

- `ScaffoldFabPosition::Start` / `EndOverlay` — upstream `FabPosition` is a four-value value class
  (`Start` / `Center` / `End` / `EndOverlay`, `Scaffold.kt:307-331`); winia's enum
  (`winia/src/components/scaffold.rs:18`) exposes `End` and `Center` only. `EndOverlay` is the
  position that overlaps the bottom bar (`Scaffold.kt:231`); `Start` pins the FAB to the start edge.

## Testing

```bash
cargo test -p winia --lib scaffold
cargo test -p winia --test visual_matrix scaffold_
cargo test -p winia --features debug-server --test ui_test scaffold_
```
