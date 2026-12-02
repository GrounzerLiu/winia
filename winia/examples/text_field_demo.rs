//! TextField demo — every builder method, live.
//!
//! Each card names the methods it exercises, so the demo doubles as the API list:
//! `new` / `on_value_change` / `on_search` / `modifier` / `font_size` / `enabled` / `read_only` /
//! `placeholder` / `single_line` / `max_lines` / `min_lines` / `interaction_source` / `is_error` /
//! `filled` / `outlined` / `no_container` / `colors` / `label` / `supporting_text` /
//! `visual_transformation` / `leading_icon` / `trailing_icon` / `prefix` / `suffix`.
//!
//! The top card shows what `on_value_change` receives. Since the read-only fix it reports
//! selection-only changes too (arrows, Home/End, Ctrl+A, a mouse drag), which is why dragging in
//! any field updates the readout without the text changing.
//!
//! Run with: `cargo run -p winia --example text_field_demo`.

use letclone::clone;
use winia::prelude::*;
use winia::text::field::TextFieldColors;
use winia::text::transformation::PasswordTransformation;

#[path = "common/settings.rs"]
mod settings;

const CARD: Color = Color {
    r: 0x2A,
    g: 0x27,
    b: 0x2E,
    a: 255,
};
const MUTED: Color = Color {
    r: 0x9E,
    g: 0x9A,
    b: 0xA6,
    a: 255,
};

/// Material Symbols `search`.
const SEARCH_ICON: &str = "M15.5,14h-0.79l-0.28,-0.27C15.41,12.59 16,11.11 16,9.5 16,5.91 13.09,3 9.5,3S3,5.91 3,9.5 5.91,16 9.5,16c1.61,0 3.09,-0.59 4.23,-1.57l0.27,0.28v0.79l5,4.99L20.49,19l-4.99,-5zM9.5,14C7.01,14 5,11.99 5,9.5S7.01,5 9.5,5 14,7.01 14,9.5 11.99,14 9.5,14z";
/// Material Symbols `visibility`.
const VISIBILITY_ICON: &str = "M12,4.5C7,4.5 2.73,7.61 1,12c1.73,4.39 6,7.5 11,7.5s9.27,-3.11 11,-7.5c-1.73,-4.39 -6,-7.5 -11,-7.5zM12,17c-2.76,0 -5,-2.24 -5,-5s2.24,-5 5,-5 5,2.24 5,5 -2.24,5 -5,5zM12,9c-1.66,0 -3,1.34 -3,3s1.34,3 3,3 3,-1.34 3,-3 -1.34,-3 -3,-3z";

pub fn main() {
    winia::run_app!(|ctx| {
        WiniaTheme::auto(ctx, |ctx| {
            Window::new()
                .size(720.0, 1000.0)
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
    // One State per field, so the demo shows the controlled model the API is built around.
    let basic = ctx.remember(|| State::new(TextFieldValue::new(""))).get();
    let sink = ctx.remember(|| State::new(TextFieldValue::new(""))).get();
    let outlined = ctx.remember(|| State::new(TextFieldValue::new(""))).get();
    let bare = ctx.remember(|| State::new(TextFieldValue::new(""))).get();
    let single = ctx.remember(|| State::new(TextFieldValue::new(""))).get();
    let multi = ctx.remember(|| State::new(TextFieldValue::new(""))).get();
    let password = ctx.remember(|| State::new(TextFieldValue::new(""))).get();
    let locked = ctx
        .remember(|| State::new(TextFieldValue::new("read-only value — focus, select, copy")))
        .get();
    let disabled = ctx
        .remember(|| State::new(TextFieldValue::new("disabled value")))
        .get();
    let tinted = ctx.remember(|| State::new(TextFieldValue::new(""))).get();
    let shared = ctx.remember(|| State::new(TextFieldValue::new(""))).get();
    // Callback readouts and the two live switches.
    let last_change = ctx.remember(|| State::new("nothing yet".to_owned())).get();
    let search_status = ctx
        .remember(|| State::new("search not fired".to_owned()))
        .get();
    let error = ctx.remember(|| State::new(false)).get();
    let enabled = ctx.remember(|| State::new(true)).get();
    let interaction = ctx.remember(MutableInteractionSource::new).get();
    let theme = WiniaTheme::colors();
    let mut tinted_colors = TextFieldColors::filled_from_theme(&theme);
    tinted_colors.container = theme.primary_container;
    tinted_colors.cursor = theme.on_primary_container;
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
            Text::new("TextField").font_size(24.0).build(ctx);
            Text::new("Every builder method, with a caption naming it.")
                .font_size(13.0)
                .color(MUTED)
                .build(ctx);

            // 1. What the callback receives.
            card(ctx, |ctx| {
                Text::new("on_value_change — text AND selection").font_size(12.0).color(MUTED).build(ctx);
                Text::new(last_change.get()).font_size(13.0).build(ctx);
                Text::new("Arrow keys, Home/End, Ctrl+A and mouse drags update this too.")
                    .font_size(11.0)
                    .color(MUTED)
                    .build(ctx);
            });

            // 2. new + placeholder + on_value_change.
            card(ctx, |ctx| {
                Text::new("new(State<TextFieldValue>) / placeholder / on_value_change")
                    .font_size(12.0)
                    .color(MUTED)
                    .build(ctx);
                let value = basic.clone();
                let sink_state = last_change.clone();
                TextField::new(basic.clone())
                    .on_value_change(move |v| {
                        sink_state.set(format!(
                            "{{text: {:?}, selection: {}..{}}}",
                            v.text.replace('\n', "\\n"),
                            v.selection.start,
                            v.selection.end
                        ));
                    })
                    .placeholder(|ctx| {
                        Text::new("Type here").build(ctx);
                    })
                    .modifier(Modifier::new().test_tag("tf-basic"))
                    .build(ctx);
                let _ = value;
            });

            // 3. The kitchen sink on the filled variant.
            card(ctx, |ctx| {
                Text::new(
                    "label / supporting_text / leading_icon / trailing_icon / prefix / suffix / font_size",
                )
                .font_size(12.0)
                .color(MUTED)
                .build(ctx);
                TextField::new(sink.clone())
                    .label(|ctx| {
                        Text::new("Amount").build(ctx);
                    })
                    .placeholder(|ctx| {
                        Text::new("0.00").build(ctx);
                    })
                    .supporting_text("USD — the suffix is the currency")
                    .leading_icon(|ctx| {
                        Icon::new(IconSource::svg_path(SEARCH_ICON)).build(ctx);
                    })
                    .trailing_icon(|ctx| {
                        Icon::new(IconSource::svg_path(VISIBILITY_ICON)).build(ctx);
                    })
                    .prefix(|ctx| {
                        Text::new("$").build(ctx);
                    })
                    .suffix(|ctx| {
                        Text::new("USD").build(ctx);
                    })
                    .font_size(18.0)
                    .modifier(Modifier::new().test_tag("tf-sink"))
                    .build(ctx);
            });

            // 4. outlined + is_error, toggled live.
            card(ctx, |ctx| {
                Text::new("outlined / is_error / label / supporting_text")
                    .font_size(12.0)
                    .color(MUTED)
                    .build(ctx);
                TextField::new(outlined.clone())
                    .outlined()
                    .is_error(error.get())
                    .label(|ctx| {
                        Text::new("Outlined").build(ctx);
                    })
                    .supporting_text(if error.get() {
                        "this message turns red with the outline"
                    } else {
                        "switch below toggles is_error at runtime"
                    })
                    .build(ctx);
                labelled_switch(ctx, "is_error", "tf-error", error.clone());
            });

            // 5. no_container + font_size.
            card(ctx, |ctx| {
                Text::new("no_container / font_size")
                    .font_size(12.0)
                    .color(MUTED)
                    .build(ctx);
                TextField::new(bare.clone())
                    .no_container()
                    .font_size(20.0)
                    .placeholder(|ctx| {
                        Text::new("bare field, 20 sp").build(ctx);
                    })
                    .build(ctx);
            });

            // 6. single_line + on_search.
            card(ctx, |ctx| {
                Text::new("single_line / on_search / prefix")
                    .font_size(12.0)
                    .color(MUTED)
                    .build(ctx);
                TextField::new(single.clone())
                    .single_line(true)
                    .on_search({
                        clone!(search_status);
                        move |v| search_status.set(format!("searched: {:?}", v.text))
                    })
                    .prefix(|ctx| {
                        Icon::new(IconSource::svg_path(SEARCH_ICON)).build(ctx);
                    })
                    .placeholder(|ctx| {
                        Text::new("Search, then press Enter").build(ctx);
                    })
                    .build(ctx);
                Text::new(search_status.get()).font_size(12.0).color(MUTED).build(ctx);
            });

            // 7. Multi-line: min_lines / max_lines.
            card(ctx, |ctx| {
                Text::new("min_lines / max_lines (multi-line, Enter inserts a newline)")
                    .font_size(12.0)
                    .color(MUTED)
                    .build(ctx);
                TextField::new(multi.clone())
                    .min_lines(3)
                    .max_lines(5)
                    .placeholder(|ctx| {
                        Text::new("Three lines tall, five at most").build(ctx);
                    })
                    .supporting_text("the container reserves min_lines and caps at max_lines")
                    .build(ctx);
            });

            // 8. visual_transformation.
            card(ctx, |ctx| {
                Text::new("visual_transformation (PasswordTransformation)")
                    .font_size(12.0)
                    .color(MUTED)
                    .build(ctx);
                TextField::new(password.clone())
                    .label(|ctx| {
                        Text::new("Password").build(ctx);
                    })
                    .visual_transformation(PasswordTransformation::default())
                    .build(ctx);
            });

            // 9. read_only and enabled.
            card(ctx, |ctx| {
                Text::new("read_only / enabled(false)")
                    .font_size(12.0)
                    .color(MUTED)
                    .build(ctx);
                TextField::new(locked.clone())
                    .read_only(true)
                    .label(|ctx| {
                        Text::new("read_only — no IME, selection still works").build(ctx);
                    })
                    .build(ctx);
                TextField::new(disabled.clone())
                    .enabled(enabled.get())
                    .label(|ctx| {
                        Text::new("enabled" ).build(ctx);
                    })
                    .supporting_text("the switch flips enabled at runtime")
                    .build(ctx);
                labelled_switch(ctx, "enabled", "tf-enabled", enabled.clone());
            });

            // 10. colors + a shared interaction_source.
            card(ctx, |ctx| {
                Text::new("colors / interaction_source (one source, two fields)")
                    .font_size(12.0)
                    .color(MUTED)
                    .build(ctx);
                TextField::new(tinted.clone())
                    .colors(tinted_colors.clone())
                    .label(|ctx| {
                        Text::new("Tinted").build(ctx);
                    })
                    .interaction_source(interaction.clone())
                    .build(ctx);
                TextField::new(shared.clone())
                    .interaction_source(interaction.clone())
                    .placeholder(|ctx| {
                        Text::new("shares the interaction source above").build(ctx);
                    })
                    .build(ctx);
                Text::new(format!(
                    "interaction source focused: {}",
                    interaction.is_focused()
                ))
                .font_size(12.0)
                .color(MUTED)
                .build(ctx);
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
                .background(CARD, Shape::rounded(12.0)),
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
            Text::new(title).font_size(12.0).color(MUTED).build(ctx);
            Switch::new(state.get())
                .modifier(Modifier::new().test_tag(tag.to_owned()))
                .on_checked_change(move |checked| state.set(checked))
                .build(ctx, |_| {});
        });
}
