# Tooltip component

> Branch: `tooltips`
> Reference: M3 specs (m3.material.io/components/tooltips/specs) + Jetpack Compose material3 `Tooltip.kt`

## 1. API

```rust
// Plain tooltip (text shown above the anchor)
Tooltip::new("This is a plain tooltip")
    .build(ctx, |ctx| { /* anchor content (Button, etc.) */ });

// Custom content (Rich tooltip — title/body/buttons are built by the caller)
Tooltip::new("")
    .content(|ctx: &mut ComposeCtx| { /* rich content */ })
    .visible(show_state.clone())      // external visibility control (merged with hover)
    .no_hover()                        // disables hover triggering (external control only)
    .build(ctx, |ctx| { /* anchor */ });

// Common setters
    .position(PopupPosition)   // defaults to TopCenter (centered above the anchor)
    .offset(x, y)              // defaults to (0, 8) — 8dp gap from the anchor
```

- Trigger: default **hover** (the anchor carries a hoverable; show on enter, hide on leave); `.visible(State)` merges
  the external control (shown when either is true); `.no_hover()` disables hover, external control only.
- Structure: `TooltipBox` (same name as Compose) — the anchor content mounts on the main tree and the tooltip floating layer is
  positioned above the anchor through the overlay mechanism.

## 2. Structure and defaults (M3 specs)

**Plain tooltip**:
| Item | Value |
|---|---|
| Container | `inverse_surface` + 8dp corner radius + 8dp padding + 180dp wide |
| Text | `inverse_on_surface` + 14sp + 4 lines |
| Positioning | centered above the anchor (`TopCenter`) + 8dp gap |

**Rich tooltip** (built by the caller via `.content()`):
| Item | Value |
|---|---|
| Container | `surface_container` + 4dp corner radius + 16dp padding |
| Text | title onSurface 14sp / body onSurfaceVariant 12sp |
| Structure | title + body + at most 2 buttons (M3: subhead/supporting/action) |

## 3. Implementation details

- **Structure** (aligned with DropdownMenu): anchor container (with a hoverable interaction source) → `ctx.open_overlay`
  registers the floating layer → a separate overlay composer composes the tooltip content + positions it against the main-tree anchor.
- **Trigger**: the anchor `hoverable(&interaction)` → `is_hovered()` (`get()` registers a dependency,
  hover enter/leave triggers recomposition) → `show = hover && external` → `record_overlay_active` +
  `open_overlay` (show=false records false → sync removal, aligned with the Popup/Dialog parameterization).
- **Overlay content key**: ⚠ the content is composed in a **separate composer**, and the closure is outside the
  `#[composable]` injection — calling `ctx.next_key()` directly panics with "cannot obtain a stable key". It must be
  wrapped in `ctx.key(0, |ctx| ...)` (a fixed key for stable reuse).
- **Nested hover support (app.rs fix)**: `update_hover` originally emitted only the **innermost** hoverable —
  when the Tooltip anchor container has a hoverable, an inner Button (clickable also carries a hoverable) would steal
  the event → the outer layer never receives Enter → the tooltip does not show. Now **all hoverables on the path** receive
  independent Enter/Exit (a `hovered_slots` HashSet, matching Compose where every hoverable receives events independently).
- **Positioning**: reuses PopupPosition anchor positioning (TopCenter = centered above the anchor), offset 8dp.

## 4. Known limitations / to improve

- **Appear/disappear animation**: the Compose tooltip has a fade-in/fade-out transition; currently it shows/hides instantly
  (AnimatedVisibility overlay content could be wired in later).
- **positionProvider adaptation**: Compose flips automatically by the anchor position (flips below when there is not enough space above);
  currently fixed TopCenter (`position` can be changed manually).
- **focusable**: the Compose TooltipBox has a focusable parameter (shown when keyboard-focused); currently absent.
- **Global exclusivity**: Compose's `MutatorMutex` guarantees only one tooltip shows at a time; currently absent.
