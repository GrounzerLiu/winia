# Visual Regression Matrix

Winia's visual regression matrix lives in `winia/tests/visual_matrix.rs`, running windowless tests on a CPU Skia raster surface.

## Coverage

The matrix always walks the following dimensions:

- Theme: Material 3 light / dark
- Layout direction: LTR / RTL
- Typography: default tokens / custom `body_large`, `body_small`, `label_large`

So every component passes through `2 × 2 × 2 = 8` deterministic samples. The current sample set includes:

- Chip Assist, selected Filter, disabled Input
- TextField Filled supporting, Outlined placeholder/error, disabled Filled
- enabled Elevated Button, disabled Button
- enabled Regular FloatingActionButton, disabled FAB

Each combination checks that tagged nodes exist, have valid sizes, and actually draw pixels; RTL additionally asserts horizontal mirroring with two child nodes of different widths. The TopAppBar base matrix covers the heights and existence of Standard/CenterAligned/Medium/Large; a separate scroll-color probe samples the `container` / `scrolled_container` background pixels precisely, verifying that a single-row bar still measures 64dp after a positive offset, that two-row bars change color by the collapse fraction, and custom colors.

## Why no golden images

The repo currently has no cross-platform font, Skia backend, or image-baseline management infrastructure. Font antialiasing, platform fonts, shadows, and animation would make per-pixel goldens unstable across environments. The matrix therefore uses semantic-level assertions:

- Fixed seed `0x6750A4`.
- Explicitly uses `with_theme_typography_and_direction`, not the OS-dependent `WiniaTheme::auto`.
- Fixed viewport `520 × 420` and layout constraints.
- Ripple, animated shadows, and antialiased edges are not treated as single-frame color baselines.

## Running

```bash
cargo test -p winia --test visual_matrix
cargo test -p winia --test layout_snapshot
cargo test -p winia --test render_snapshot
```

Real-window UI tests are still used for interaction, focus, scrolling, and recomposition behavior; they are not a replacement for this windowless visual matrix.
