//! TextField demo — every builder method, each shown as a filled/outlined pair.
//!
//! Every field card puts the two M3 containers side by side (left filled, right outlined) on the same
//! `State`, so the pair is comparable and the controlled model is visible: typing in either updates
//! both and the readout. The captions name the methods exercised: `new` / `on_value_change` /
//! `on_search` / `modifier` / `font_size` / `enabled` / `read_only` / `placeholder` / `single_line` /
//! `max_lines` / `min_lines` / `interaction_source` / `is_error` / `filled` / `outlined` /
//! `no_container` / `colors` / `label` / `supporting_text` / `text_style` / `supporting_text_content` / `scroll_state` / `visual_transformation` / `leading_icon` /
//! `trailing_icon` / `prefix` / `suffix`.
//!
//! The top card shows what `on_value_change` receives: text and selection (selection-only changes are
//! reported too, which is why dragging in a field updates it without the text changing).
//!
//! Run with: `cargo run -p winia --example text_field_demo`.

use letclone::clone;
use winia::prelude::*;
use winia::text::field::TextFieldColors;
use winia::text::transformation::PasswordTransformation;

#[path = "common/settings.rs"]
mod settings;


/// Material Symbols `search`.
const SEARCH_ICON: &str = "M15.5,14h-0.79l-0.28,-0.27C15.41,12.59 16,11.11 16,9.5 16,5.91 13.09,3 9.5,3S3,5.91 3,9.5 5.91,16 9.5,16c1.61,0 3.09,-0.59 4.23,-1.57l0.27,0.28v0.79l5,4.99L20.49,19l-4.99,-5zM9.5,14C7.01,14 5,11.99 5,9.5S7.01,5 9.5,5 14,7.01 14,9.5 11.99,14 9.5,14z";
/// Material Symbols `visibility`.
const VISIBILITY_ICON: &str = "M12,4.5C7,4.5 2.73,7.61 1,12c1.73,4.39 6,7.5 11,7.5s9.27,-3.11 11,-7.5c-1.73,-4.39 -6,-7.5 -11,-7.5zM12,17c-2.76,0 -5,-2.24 -5,-5s2.24,-5 5,-5 5,2.24 5,5 -2.24,5 -5,5zM12,9c-1.66,0 -3,1.34 -3,3s1.34,3 3,3 3,-1.34 3,-3 -1.34,-3 -3,-3z";

pub fn main() {
    winia::run_app!(|ctx| {
        WiniaTheme::auto(ctx, |ctx| {
            Window::new()
                .size(1000.0, 1000.0)
                .title("Text field demo")
                .build(ctx, |ctx| {
                    settings::shell("Text field", ctx, demo_body);
                });
        });
    });
}

#[composable]
fn demo_body(ctx: &mut ComposeCtx, scaffold: ScaffoldContentPadding) {
    let scroll = ctx.remember(ScrollState::new).get();
    // One State PER FIELD: the filled and outlined halves of a pair are independent, so typing on
    // one side leaves the other alone.
    let (basic_filled, basic_outlined) = pair_states(ctx, "");
    let bare_field = ctx.remember(|| TextFieldValue::new(""));
    let (sink_filled, sink_outlined) = pair_states(ctx, "");
    let (error_filled, error_outlined) = pair_states(ctx, "");
    let (single_filled, single_outlined) = pair_states(ctx, "");
    let (multi_filled, multi_outlined) = pair_states(ctx, "");
    let (password_filled, password_outlined) = pair_states(ctx, "secret");
    let (locked_filled, locked_outlined) =
        pair_states(ctx, "read-only value — focus, select, copy");
    let (disabled_filled, disabled_outlined) = pair_states(ctx, "disabled value");
    let (tinted_filled, tinted_outlined) = pair_states(ctx, "");
    let (styled_filled, styled_outlined) = pair_states(ctx, "style colour in error");
    let (content_sup_filled, content_sup_outlined) = pair_states(ctx, "");
    let (scroll_filled, scroll_outlined) = pair_states(
        ctx,
        "abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz",
    );
    let scroll_state = ctx
        .remember(|| {
            winia::components::TextFieldScrollState::with_initial(
                winia::scroll::overscroll::Orientation::Horizontal,
                120.0,
            )
        })
        .get();
    let (vscroll_filled, vscroll_outlined) = pair_states(ctx, &("line\n".repeat(19) + "line"));
    let vscroll_state = ctx
        .remember(|| {
            winia::components::TextFieldScrollState::with_initial(
                winia::scroll::overscroll::Orientation::Vertical,
                120.0,
            )
        })
        .get();
    let (bare_a, bare_b) = pair_states(ctx, "bare value");
    let plain_field = ctx.remember(|| TextFieldValue::new(""));
    let last_change = ctx.remember(|| "nothing yet".to_owned());
    let search_status = ctx.remember(|| "search not fired".to_owned());
    let error = ctx.remember(|| false);
    let enabled = ctx.remember(|| true);
    // Each field owns its interaction source too: sharing one made both halves show focus.
    let interaction_filled = ctx.remember(MutableInteractionSource::new).get();
    let interaction_outlined = ctx.remember(MutableInteractionSource::new).get();
    let interaction_plain = ctx.remember(MutableInteractionSource::new).get();
    let theme = WiniaTheme::colors();
    let mut tinted_colors = TextFieldColors::filled_from_theme(&theme);
    tinted_colors.container = theme.primary_container;
    tinted_colors.cursor = theme.on_primary_container;
    tinted_colors.indicator_focused = theme.primary;
    tinted_colors.label_focused = theme.on_primary_container;

    Column::new()
        .spacing(14.0)
        .modifier(
            Modifier::new()
                .fill_max_size()
                .padding_sides(scaffold.start, scaffold.top, scaffold.end, scaffold.bottom)
                .padding(16.0)
                .vertical_scroll(scroll),
        )
        .build(ctx, |ctx| {
            Text::new(
                "Every builder method; each card pairs filled with outlined, each side its own State.",
            )
                .font_size(13.0)
                .color(WiniaTheme::colors().on_surface_variant)
                .build(ctx);

            // 1. The callback.
            card(ctx, |ctx| {
                Text::new("on_value_change — text AND selection")
                    .font_size(12.0)
                    .color(WiniaTheme::colors().on_surface_variant)
                    .build(ctx);
                Text::new(last_change.get()).font_size(13.0).build(ctx);
                Text::new("Arrow keys, Home/End, Ctrl+A and mouse drags update this too.")
                    .font_size(11.0)
                    .color(WiniaTheme::colors().on_surface_variant)
                    .build(ctx);
            });

            // 1b. Verification for the latest changes: textStyle colour precedence (M3's
            // `textStyle.color.takeOrElse { colors.textColor(...) }`) and composable
            // supportingText. The styled pair is in ERROR: its text must stay the style's red,
            // not switch to the error colour. The content pair's green two-line supporting
            // text is composable content (measured slot), not the aux-drawn string form.
            card(ctx, |ctx| {
                caption(
                    ctx,
                    "text_style colour wins in error (takeOrElse) / supporting_text_content",
                );
                twins(
                    ctx,
                    |ctx| {
                        TextField::new(styled_filled.clone())
                            .is_error(true)
                            .text_style(
                                winia::text::TextStyle::new()
                                    .color(Color::from_argb(255, 220, 40, 30)),
                            )
                            .supporting_text("error state - text stays the style colour")
                            .modifier(Modifier::new().test_tag("tf-styled-filled"))
                            .build(ctx);
                    },
                    |ctx| {
                        TextField::new(styled_outlined.clone())
                            .outlined()
                            .is_error(true)
                            .text_style(
                                winia::text::TextStyle::new()
                                    .color(Color::from_argb(255, 220, 40, 30)),
                            )
                            .supporting_text("error state - text stays the style colour")
                            .modifier(Modifier::new().test_tag("tf-styled-outlined"))
                            .build(ctx);
                    },
                );
                twins(
                    ctx,
                    |ctx| {
                        TextField::new(content_sup_filled.clone())
                            .label(|ctx| Text::new("Amount").build(ctx))
                            .supporting_text_content(|ctx| {
                                Text::new("composable supportingText\nsecond line")
                                    .font_size(15.0)
                                    .color(Color::from_argb(255, 40, 160, 80))
                                    .build(ctx);
                            })
                            .modifier(Modifier::new().test_tag("tf-content-supporting-filled"))
                            .build(ctx);
                    },
                    |ctx| {
                        TextField::new(content_sup_outlined.clone())
                            .outlined()
                            .label(|ctx| Text::new("Amount").build(ctx))
                            .supporting_text_content(|ctx| {
                                Text::new("composable supportingText\nsecond line")
                                    .font_size(15.0)
                                    .color(Color::from_argb(255, 40, 160, 80))
                                    .build(ctx);
                            })
                            .modifier(Modifier::new().test_tag("tf-content-supporting-outlined"))
                            .build(ctx);
                    },
                );
            });

            // 1c. Hoisted scrollState: the initial offset (120px) shifts the line left
            // at rest; focusing the field reconciles the window to the caret instead.
            card(ctx, |ctx| {
                caption(ctx, "scroll_state (initial offset 120)");
                twins(
                    ctx,
                    |ctx| {
                        TextField::new(scroll_filled.clone())
                            .single_line(true)
                            .scroll_state(scroll_state.clone())
                            .modifier(Modifier::new().test_tag("tf-scroll-filled"))
                            .build(ctx);
                    },
                    |ctx| {
                        TextField::new(scroll_outlined.clone())
                            .outlined()
                            .single_line(true)
                            .scroll_state(scroll_state.clone())
                            .modifier(Modifier::new().test_tag("tf-scroll-outlined"))
                            .build(ctx);
                    },
                );
            });

            // 1d. Vertical scrollState: a bounded multiline field is a viewport — the initial
            // offset (120px) windows into the middle lines at rest; focusing the field
            // reconciles the window to the caret instead.
            card(ctx, |ctx| {
                caption(ctx, "scroll_state vertical (initial offset 120)");
                twins(
                    ctx,
                    |ctx| {
                        TextField::new(vscroll_filled.clone())
                            .scroll_state(vscroll_state.clone())
                            .modifier(
                                Modifier::new()
                                    .width(220.0)
                                    .height(110.0)
                                    .test_tag("tf-vscroll-filled"),
                            )
                            .build(ctx);
                    },
                    |ctx| {
                        TextField::new(vscroll_outlined.clone())
                            .outlined()
                            .scroll_state(vscroll_state.clone())
                            .modifier(
                                Modifier::new()
                                    .width(220.0)
                                    .height(110.0)
                                    .test_tag("tf-vscroll-outlined"),
                            )
                            .build(ctx);
                    },
                );
            });

            // 1e. Bare (no_container): the BasicTextField role — no container visuals, the
            // string supportingText is ignored; composable supporting content still parks
            // below the input (the decorationBox analogue).
            card(ctx, |ctx| {
                caption(ctx, "bare — no_container (BasicTextField role)");
                Row::new()
                    .spacing(16.0)
                    .arrangement(Arrangement::Center)
                    .modifier(Modifier::new().fill_max_width())
                    .build(ctx, |row| {
                        Column::new().spacing(4.0).build(row, |ctx| {
                            Text::new("bare plain")
                                .font_size(11.0)
                                .color(WiniaTheme::colors().on_surface_variant)
                                .build(ctx);
                            TextField::new(bare_a.clone())
                                .no_container()
                                .placeholder(|ctx| Text::new("Type here").build(ctx))
                                .modifier(Modifier::new().width(260.0).test_tag("tf-bare-plain"))
                                .build(ctx);
                        });
                        Column::new().spacing(4.0).build(row, |ctx| {
                            Text::new("bare + label + supporting")
                                .font_size(11.0)
                                .color(WiniaTheme::colors().on_surface_variant)
                                .build(ctx);
                            TextField::new(bare_b.clone())
                                .no_container()
                                .label(|ctx| Text::new("Bare label").build(ctx))
                                .supporting_text("string supporting (ignored on bare)")
                                .supporting_text_content(|ctx| {
                                    Text::new("composable supporting (drawn)")
                                        .font_size(15.0)
                                        .color(Color::from_argb(255, 40, 160, 80))
                                        .build(ctx)
                                })
                                .modifier(Modifier::new().width(260.0).test_tag("tf-bare-full"))
                                .build(ctx);
                        });
                    });
            });
            // 2. Basic.
            card(ctx, |ctx| {
                caption(ctx, "new / placeholder / on_value_change");
                twins(
                    ctx,
                    |ctx| {
                        TextField::new(basic_filled.clone())
                            .on_value_change({
                                clone!(last_change);
                                move |v| last_change.set(describe(&v))
                            })
                            .placeholder(|ctx| Text::new("Type here").build(ctx))
                            .modifier(Modifier::new().test_tag("tf-basic-filled"))
                            .build(ctx);
                    },
                    |ctx| {
                        TextField::new(basic_outlined.clone())
                            .outlined()
                            .on_value_change({
                                clone!(last_change);
                                move |v| last_change.set(describe(&v))
                            })
                            .placeholder(|ctx| Text::new("Type here").build(ctx))
                            .modifier(Modifier::new().test_tag("tf-basic-outlined"))
                            .build(ctx);
                    },
                );
            });

            // 3. Kitchen sink.
            card(ctx, |ctx| {
                caption(
                    ctx,
                    "label / supporting_text / leading_icon / trailing_icon / prefix / suffix / font_size",
                );
                twins(
                    ctx,
                    |ctx| {
                        TextField::new(sink_filled.clone())
                            .label(|ctx| Text::new("Amount").build(ctx))
                            .placeholder(|ctx| Text::new("0.00").build(ctx))
                            .supporting_text("USD — the suffix is the currency")
                            .leading_icon(|ctx| {
                                Icon::new(IconSource::svg_path(SEARCH_ICON)).build(ctx);
                            })
                            .trailing_icon(|ctx| {
                                Icon::new(IconSource::svg_path(VISIBILITY_ICON)).build(ctx);
                            })
                            .prefix(|ctx| Text::new("$").build(ctx))
                            .suffix(|ctx| Text::new("USD").build(ctx))
                            .font_size(18.0)
                            .modifier(Modifier::new().test_tag("tf-sink-filled"))
                            .build(ctx);
                    },
                    |ctx| {
                        TextField::new(sink_outlined.clone())
                            .outlined()
                            .label(|ctx| Text::new("Amount").build(ctx))
                            .placeholder(|ctx| Text::new("0.00").build(ctx))
                            .supporting_text("USD — the suffix is the currency")
                            .leading_icon(|ctx| {
                                Icon::new(IconSource::svg_path(SEARCH_ICON)).build(ctx);
                            })
                            .trailing_icon(|ctx| {
                                Icon::new(IconSource::svg_path(VISIBILITY_ICON)).build(ctx);
                            })
                            .prefix(|ctx| Text::new("$").build(ctx))
                            .suffix(|ctx| Text::new("USD").build(ctx))
                            .font_size(18.0)
                            .modifier(Modifier::new().test_tag("tf-sink-outlined"))
                            .build(ctx);
                    },
                );
            });

            // 4. is_error.
            card(ctx, |ctx| {
                caption(ctx, "is_error / label / supporting_text");
                twins(
                    ctx,
                    |ctx| {
                        TextField::new(error_filled.clone())
                            .is_error(error.get())
                            .label(|ctx| Text::new("Error").build(ctx))
                            .supporting_text("the switch flips is_error at runtime")
                            .build(ctx);
                    },
                    |ctx| {
                        TextField::new(error_outlined.clone())
                            .outlined()
                            .is_error(error.get())
                            .label(|ctx| Text::new("Error").build(ctx))
                            .supporting_text("the switch flips is_error at runtime")
                            .build(ctx);
                    },
                );
                labelled_switch(ctx, "is_error", "tf-error", error.clone());
            });

            // 5. no_container is its own variant, not a pair.
            card(ctx, |ctx| {
                caption(ctx, "no_container / font_size");
                TextField::new(bare_field.clone())
                    .no_container()
                    .font_size(20.0)
                    .placeholder(|ctx| Text::new("bare field, 20 sp — no container at all").build(ctx))
                    .build(ctx);
            });

            // 6. Single line + search.
            card(ctx, |ctx| {
                caption(ctx, "single_line / on_search / prefix");
                twins(
                    ctx,
                    |ctx| {
                        TextField::new(single_filled.clone())
                            .single_line(true)
                            .on_search({
                                clone!(search_status);
                                move |v| search_status.set(format!("searched: {:?}", v.text))
                            })
                            .prefix(|ctx| {
                                Icon::new(IconSource::svg_path(SEARCH_ICON)).build(ctx);
                            })
                            .placeholder(|ctx| Text::new("Press Enter").build(ctx))
                            .build(ctx);
                    },
                    |ctx| {
                        TextField::new(single_outlined.clone())
                            .outlined()
                            .single_line(true)
                            .on_search({
                                clone!(search_status);
                                move |v| search_status.set(format!("searched: {:?}", v.text))
                            })
                            .prefix(|ctx| {
                                Icon::new(IconSource::svg_path(SEARCH_ICON)).build(ctx);
                            })
                            .placeholder(|ctx| Text::new("Press Enter").build(ctx))
                            .build(ctx);
                    },
                );
                Text::new(search_status.get()).font_size(12.0).color(WiniaTheme::colors().on_surface_variant).build(ctx);
            });

            // 7. Multi-line.
            card(ctx, |ctx| {
                caption(ctx, "min_lines / max_lines (Enter inserts a newline)");
                twins(
                    ctx,
                    |ctx| {
                        TextField::new(multi_filled.clone())
                            .min_lines(3)
                            .max_lines(5)
                            .placeholder(|ctx| Text::new("Three lines tall").build(ctx))
                            .build(ctx);
                    },
                    |ctx| {
                        TextField::new(multi_outlined.clone())
                            .outlined()
                            .min_lines(3)
                            .max_lines(5)
                            .placeholder(|ctx| Text::new("Three lines tall").build(ctx))
                            .build(ctx);
                    },
                );
            });

            // 8. Password.
            card(ctx, |ctx| {
                caption(ctx, "visual_transformation (PasswordTransformation)");
                twins(
                    ctx,
                    |ctx| {
                        TextField::new(password_filled.clone())
                            .label(|ctx| Text::new("Password").build(ctx))
                            .visual_transformation(PasswordTransformation::default())
                            .build(ctx);
                    },
                    |ctx| {
                        TextField::new(password_outlined.clone())
                            .outlined()
                            .label(|ctx| Text::new("Password").build(ctx))
                            .visual_transformation(PasswordTransformation::default())
                            .build(ctx);
                    },
                );
            });

            // 9. read_only / enabled.
            card(ctx, |ctx| {
                caption(ctx, "read_only / enabled(false)");
                twins(
                    ctx,
                    |ctx| {
                        TextField::new(locked_filled.clone())
                            .read_only(true)
                            .label(|ctx| Text::new("read_only").build(ctx))
                            .build(ctx);
                    },
                    |ctx| {
                        TextField::new(locked_outlined.clone())
                            .outlined()
                            .read_only(true)
                            .label(|ctx| Text::new("read_only").build(ctx))
                            .build(ctx);
                    },
                );
                twins(
                    ctx,
                    |ctx| {
                        TextField::new(disabled_filled.clone())
                            .enabled(enabled.get())
                            .label(|ctx| Text::new("enabled").build(ctx))
                            .build(ctx);
                    },
                    |ctx| {
                        TextField::new(disabled_outlined.clone())
                            .outlined()
                            .enabled(enabled.get())
                            .label(|ctx| Text::new("enabled").build(ctx))
                            .build(ctx);
                    },
                );
                labelled_switch(ctx, "enabled", "tf-enabled", enabled.clone());
            });

            // 10. colours + a shared interaction source.
            card(ctx, |ctx| {
                caption(ctx, "colors / interaction_source (each field its own source)");
                twins(
                    ctx,
                    |ctx| {
                        TextField::new(tinted_filled.clone())
                            .colors(tinted_colors.clone())
                            .label(|ctx| Text::new("Tinted").build(ctx))
                            .interaction_source(interaction_filled.clone())
                            .build(ctx);
                    },
                    |ctx| {
                        TextField::new(tinted_outlined.clone())
                            .outlined()
                            .colors(tinted_colors.clone())
                            .label(|ctx| Text::new("Tinted").build(ctx))
                            .interaction_source(interaction_outlined.clone())
                            .build(ctx);
                    },
                );
                TextField::new(plain_field.clone())
                    .outlined()
                    .interaction_source(interaction_plain.clone())
                    .placeholder(|ctx| Text::new("shares the interaction source").build(ctx))
                    .build(ctx);
                Text::new(format!(
                    "focused: filled {}, outlined {}, plain {}",
                    interaction_filled.is_focused(),
                    interaction_outlined.is_focused(),
                    interaction_plain.is_focused()
                ))
                .font_size(12.0)
                .color(WiniaTheme::colors().on_surface_variant)
                .build(ctx);
            });
        });
}

/// Two independent values for one filled/outlined pair: each half owns its text and selection.
fn pair_states(
    ctx: &mut ComposeCtx,
    initial: &str,
) -> (State<TextFieldValue>, State<TextFieldValue>) {
    let filled = ctx.remember(|| TextFieldValue::new(initial));
    let outlined = ctx.remember(|| TextFieldValue::new(initial));
    (filled, outlined)
}

/// The readout line the callback cards share.
fn describe(v: &TextFieldValue) -> String {
    format!(
        "{{text: {:?}, selection: {}..{}}}",
        v.text.replace('\n', "\\n"),
        v.selection.start,
        v.selection.end
    )
}

#[composable]
fn caption(ctx: &mut ComposeCtx, text: &str) {
    Text::new(text).font_size(12.0).color(WiniaTheme::colors().on_surface_variant).build(ctx);
}

/// The two M3 containers side by side, each column labelled and weighted equally.
#[composable]
fn twins(
    ctx: &mut ComposeCtx,
    filled: impl FnOnce(&mut ComposeCtx),
    outlined: impl FnOnce(&mut ComposeCtx),
) {
    Row::new()
        .spacing(16.0)
        .arrangement(Arrangement::Center)
        .modifier(Modifier::new().fill_max_width())
        .build(ctx, |row| {
            Column::new().spacing(4.0).build(row, |ctx| {
                Text::new("filled").font_size(11.0).color(WiniaTheme::colors().on_surface_variant).build(ctx);
                filled(ctx);
            });
            Column::new().spacing(4.0).build(row, |ctx| {
                Text::new("outlined")
                    .font_size(11.0)
                    .color(WiniaTheme::colors().on_surface_variant)
                    .build(ctx);
                outlined(ctx);
            });
        });
}

#[composable]
fn card(ctx: &mut ComposeCtx, body: impl FnOnce(&mut ComposeCtx)) {
    Stack::new()
        .modifier(
            Modifier::new()
                .fill_max_width()
                .padding(16.0)
                .background(WiniaTheme::colors().surface_container_low, Shape::rounded(12.0)),
        )
        .build(ctx, |ctx| {
            Column::new()
                .spacing(10.0)
                .modifier(Modifier::new().fill_max_width())
                .build(ctx, |ctx| body(ctx));
        });
}

#[composable]
fn labelled_switch(ctx: &mut ComposeCtx, title: &str, tag: &str, state: State<bool>) {
    Row::new()
        .spacing(12.0)
        .modifier(Modifier::new().fill_max_width())
        .build(ctx, |ctx| {
            Text::new(title).font_size(12.0).color(WiniaTheme::colors().on_surface_variant).build(ctx);
            Switch::new(state.get())
                .modifier(Modifier::new().test_tag(tag.to_owned()))
                .on_checked_change(move |checked| state.set(checked))
                .build(ctx, |_| {});
        });
}
