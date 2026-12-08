# ListItem

Winia's `ListItem` aligns with the slot structure and height tokens of AndroidX Material 3 `ListItem`, suitable for settings pages, message lists, and scrollable content lists.

Implementation references:

- [`ListItem.kt`](https://cs.android.com/androidx/platform/frameworks/support/+/androidx-main:compose/material3/material3/src/commonMain/kotlin/androidx/compose/material3/ListItem.kt)
- [`ListItemDefaults.kt`](https://cs.android.com/androidx/platform/frameworks/support/+/androidx-main:compose/material3/material3/src/commonMain/kotlin/androidx/compose/material3/ListItemDefaults.kt)
- [`ListTokens.kt`](https://cs.android.com/androidx/platform/frameworks/support/+/androidx-main:compose/material3/material3/src/commonMain/kotlin/androidx/compose/material3/tokens/ListTokens.kt)
- [`ListSamples.kt`](https://cs.android.com/androidx/platform/frameworks/support/+/androidx-main:compose/material3/material3/samples/src/main/java/androidx/compose/material3/samples/ListSamples.kt)

## Height and spacing

| Variant | Height | Usage |
|---|---:|---|
| One line | 56dp | Headline only |
| Two lines | 72dp | Headline plus overline or supporting |
| Three lines | 88dp | Both overline and supporting provided |

The horizontal inset is 16dp, and the gap between the leading slot, the text column and the trailing slot
is 16dp as well (`LeadingContentEndPadding` / `TrailingContentStartPadding`). The vertical inset is 8dp for
the one- and two-line layouts and 12dp for the three-line one, matching Compose's
`verticalPadding(listItemType)`. The component fills its parent's width by default; an external `modifier`
is applied after the default one, so it can add size, background or test tags.

## Slots

```rust
ListItem::new(|ctx| {
    Text::new("Headline").build(ctx);
})
.overline_content(|ctx| Text::new("Overline").build(ctx))
.supporting_content(|ctx| Text::new("Supporting").build(ctx))
.leading_content(|ctx| Icon::svg_path("M12 5v14M5 12h14").build(ctx))
.trailing_content(|ctx| Text::new("›").build(ctx))
.on_click(|| {})
.build(ctx);
```

The headline uses Typography's `body_large`, the supporting text uses `body_medium`, and the overline uses `label_small`. Leading, trailing, and auxiliary text default to `on_surface_variant`; the disabled state uses roughly 38% content color and does not register click, focus, or ripple interactions.

## LazyColumn

ListItem can be used directly as the item content of a `LazyColumn`. The list updates its cache based on the measured actual height, so one-line, two-line, and three-line items can be mixed:

```rust
LazyColumn::new()
    .modifier(Modifier::new().fill_max_size())
    .items_plain(3, |ctx, index| {
        ListItem::new(move |ctx| Text::new(format!("Item {index}")).build(ctx))
            .build(ctx);
    })
    .build(ctx);
```

The current version implements the standard slots, colors, enabled, interaction source, and clickable overloads; selected/checked variants, semantics, baseline alignment, and Material Expressive extensions remain out of scope for now.
