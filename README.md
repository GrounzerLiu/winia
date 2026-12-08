# Winia v2

A declarative cross-platform GUI framework based on **winit + skia-safe**, with an architecture modeled on Jetpack Compose, implemented in pure Rust.

Declarative composition (`#[composable]` functions and content closures), chained modifiers, incremental recomposition, and an in-house layout/animation engine. Rendering uses Skia Graphite on wgpu, with no external UI framework dependency.

> Default branch: `v2` (the merge mainline). The project is still evolving, but the core features are usable and covered by tests.

## Quick start

```rust
use winia::prelude::*;

#[composable]
fn counter(ctx: &mut ComposeCtx) {
    let count = ctx.remember(|| 0i32);
    Column::new()
        .modifier(Modifier::new().fill_max_size().padding(16.0))
        .build(ctx, |ctx| {
            Text::new(format!("Count: {}", count.get())).build(ctx);
            Button::new()
                .on_click(move || count.update(|v| *v += 1))
                .build(ctx, |ctx| { Text::new("+1").build(ctx); });
        });
}

fn main() {
    winia::run_app!(|ctx| {
        WiniaTheme::auto(ctx, |ctx| {
            Window::new()
                .size(400.0, 500.0)
                .title("Counter")
                .build(ctx, |ctx| { counter(ctx); });
        });
    });
}
```

## Features

- **Components**: Text / RichText / TextField / Button / FloatingActionButton / TopAppBar / Scaffold / ListItem / LazyColumn / Column / Row / Stack / SelectionContainer / Window (multi-window) / Popup / Dialog / DropdownMenu / AnimatedVisibility / AnimatedContent / AnimatedSize / Crossfade
- **Modifier**: layout (size / padding / offset / align / aspectRatio / requiredSize / weight / scroll), drawing (background / border / clip / shadow / blur / backdropBlur), graphics layers (alpha / scale / rotate / rotationX/Y / cameraDistance / shadowElevation / transformOrigin / clip), interaction (clickable / focusable / hoverable / tap / double-tap / long-press / drag / key / pointer), and the ripple `ripple`
- **Interaction sources**: `MutableInteractionSource` + `ComponentState` (press / focus / hover / drag), with Button state color picking and shadows
- **Animation**: Tween / Spring / Keyframes / Repeatable / Decay + the `animate_*AsState` family + AnimatedVisibility / AnimatedContent / AnimatedSize / Crossfade
- **Rendering**: Skia Graphite/wgpu, GraphicsLayer 2D/3D transforms, HiDPI, and backdrop blur (immediate snapshots aligned with Compose semantics).
- **Debugging**: the `debug-server` feature — a WebSocket debug channel (simulated clicks/scroll/screenshot/read layout tree)
- **Rendering**: `Brush` gradient fills (linear / radial / sweep + stops / tile modes, `Modifier::background_brush`; see `docs/brush.md`)
- **Accessibility**: the `semantics` tree (role / name / state, `Modifier::semantics`) + the `accessibility` feature — a Windows UI Automation bridge so screen readers can read and operate the interface (off by default; see `docs/semantics.md`)

## Running and testing

```bash
cargo run -p winia --example counter          # counter + scrolling + multi-window example
cargo test -p winia --lib                     # 730 unit/layout/render tests
cargo test --test ui_test --features debug-server  # UI integration tests (real windows)
```

The Graphite/wgpu Skia variant builds from source and needs a C++ toolchain plus LLVM/Clang. See
[rendering-backends.md](docs/rendering-backends.md) for Windows path and `CARGO_HOME` requirements.

More examples live in `winia/examples/` (13 of them: animation, components, gestures, GraphicsLayer, interaction, Overlay, TextField, selection, text and rich text, and more).

## Documentation

- [Button component docs](docs/button.md) — Button API, implementation details, and unimplemented items
- [Icon component docs](docs/icon.md) — Icon API, implementation details, variable font axes, and unimplemented items
- [Floating Action Button docs](docs/floating-action-button.md) — the M3 icon FAB, sizes, colors, and interaction
- [ListItem docs](docs/list-item.md) — M3 one-/two-/three-line list items, slots, and LazyColumn integration
- [Typography docs](docs/typography.md) — M3 type tokens, inheritance priority, and the compatibility strategy
- [Scroll subsystem review checklist](docs/scroll-review.md) — item-by-item checks of state/modifiers/wheel/nesting/fling/bounce/scrollbar; the defects and missing APIs are fixed, with measured numbers
- [Text subsystem review checklist](docs/text-review.md) — item-by-item defect/difference/missing-API checks against Compose, with measured numbers and reasons fixes were skipped
- [TextField review checklist](docs/text-field-review.md) — bugs, Compose gaps and authoring-guide conformance found by the 2026-12-03 review
- [Selection subsystem review checklist](docs/selection-review.md) — SelectionContainer and its drag pipeline checked against Compose, with measured numbers and reasons fixes were skipped
- [Visual regression matrix](docs/visual-regression.md) — light/dark, LTR/RTL, custom Typography, and component semantic snapshots
- [TopAppBar docs](docs/top-app-bar.md) — the four height variants, Typography, and shared-scroll offset collapsing
- [Scaffold docs](docs/scaffold.md) — top/bottom/content/FAB page layout and RTL positioning
- [Nested Scroll docs](docs/nested-scroll.md) — pre/post scroll, TopAppBarState, and the behavior factory
- [Scroll layout study](docs/scroll-study.md) — layering, protocols, the full path of one wheel tick/one drag, and the gap list vs Compose
- [Animation review](docs/animation-review.md) — against animation-core 1.13.0-beta01: fixed / open / missing
- [Debug Server guide](docs/debug-server.md) — the WS/stdin debug channel: event injection, the layout tree (including overlays), frame capture
- [Architecture doc](docs/architecture.md) — the current module layering, one frame's flow, and each subsystem compared with Compose
- [Compose gap audit](docs/compose-gap-audit.md) — non-component runtime, UI-core, navigation, and platform gaps (v2 @ 64155b0)
- [Permission design](docs/permissions-design.md) — capability model, platform backends, special permissions, and request flow
- [Back navigation design](docs/back-navigation.md) — Android back gesture and predictive back: dispatcher, JNI bridge, NavDisplay preview pop, overlay unification
- [Windowing design](docs/windowing-design.md) — window identity, lifetime and state: four invariants, one authority per attribute, close pipeline, command queue
- [Component authoring contract](docs/component-authoring.md) — the MUST/SHOULD rules for new components, each with the failure it prevents
- [v2 design notes](docs/v2-design-notes.md) — the design intent and decision log from the v1→v2 round (historical; paths outdated)
- [UI testing framework](docs/ui-testing.md) — how to use the integration tests and their pitfalls

## Workspace

| Crate | Purpose |
|-------|---------|
| `winia` | UI framework core: composition, layout, rendering, animation and components |
| `winia-macros` | Procedural macros: `#[composable]`, `#[app_root]`, `run_app!` |
| `material-shapes` | Material 3 shape geometry used by `MaterialShapes` |
| `winia-material-symbols-*` | Optional embedded Material Symbols icon fonts |

## Development status

- [x] Composition engine: incremental recomposition (Skip), two-stage dependency registration, a stable key mechanism
- [x] Layout: three-stage measuring + constant folding + RTL + scrolling
- [x] Rendering: the Modifier chain + GraphicsLayer (2D/3D/shadows) + background blur
- [x] Components and interaction: see the feature list above (including InteractionSource and the ripple)
- [x] Animation system: value/color/size animations + container animations
- [ ] Long term: LazyColumn, the TextField label/built-in container visuals, and the remaining Compose alignment items

## License

Apache-2.0
