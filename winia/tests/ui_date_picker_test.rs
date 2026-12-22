//! UI integration coverage for `date_picker_demo` (compiled into `fixture_all` as `date_picker`).
//!
//! Covers:
//! - `horizontalScrollAxisRange` / `verticalScrollAxisRange` overridden to `0..0` on month lists
//!   and `paneTitle` exposed when opening the year panel.
//! - `DateRangePicker` day selection updating `drp-readout`.
//! - `DateRangePicker` dual-input mode rejecting invalid dates with an error message.
//! - Light / Dark / Auto / RTL / LTR switching via the Settings sheet without collapsing the
//!   calendar (`ctx.key` relative sibling counter regression) and updating themed card surfaces.

#[path = "ui/support.rs"]
mod ui;

use serde_json::Value;
use std::time::{Duration, Instant};
use ui::UiTest;

fn walk_nodes<'a>(node: &'a Value, f: &mut impl FnMut(&'a Value)) {
    f(node);
    if let Some(children) = node.get("children").and_then(Value::as_array) {
        for child in children {
            walk_nodes(child, f);
        }
    }
}

fn walk_main_and_overlays<'a>(root: &'a Value, f: &mut impl FnMut(&'a Value)) {
    if let Some(main) = root.get("main").and_then(Value::as_array) {
        for node in main {
            walk_nodes(node, f);
        }
    }
    if let Some(overlays) = root.get("overlays").and_then(Value::as_array) {
        for overlay in overlays {
            if let Some(tree) = overlay.get("tree").and_then(Value::as_array) {
                for node in tree {
                    walk_nodes(node, f);
                }
            }
        }
    }
}

fn parse_scroll_token(mod_str: &str, prefix: &str) -> f32 {
    for part in mod_str.split('|') {
        if let Some(rest) = part.strip_prefix(prefix)
            && let Some(num) = rest.strip_suffix(')')
            && let Ok(val) = num.parse::<f32>()
        {
            return val;
        }
    }
    0.0
}

/// Walk the debug tree JSON with ancestor `vscroll(...)` / `hscroll(...)` offsets subtracted so
/// returned rectangles match window logical coordinates (including inside `LazyColumn`).
fn find_tag_screen(tree: &Value, tag: &str) -> Option<(f32, f32, f32, f32)> {
    fn walk(n: &Value, ax: f32, ay: f32, tag: &str) -> Option<(f32, f32, f32, f32)> {
        if let Some(arr) = n.as_array() {
            return arr.iter().find_map(|child| walk(child, ax, ay, tag));
        }
        let (x, y) = match n.get("pos").and_then(Value::as_array) {
            Some(p) if p.len() >= 2 => (
                ax + p[0].as_f64().unwrap_or(0.0) as f32,
                ay + p[1].as_f64().unwrap_or(0.0) as f32,
            ),
            _ => (ax, ay),
        };
        if n.get("tag").and_then(Value::as_str) == Some(tag) {
            let (w, h) = match n.get("size").and_then(Value::as_array) {
                Some(s) if s.len() >= 2 => (
                    s[0].as_f64().unwrap_or(0.0) as f32,
                    s[1].as_f64().unwrap_or(0.0) as f32,
                ),
                _ => (0.0, 0.0),
            };
            return Some((x, y, w, h));
        }
        let mod_str = n.get("mod").and_then(Value::as_str).unwrap_or("");
        let sx = parse_scroll_token(mod_str, "hscroll(");
        let sy = parse_scroll_token(mod_str, "vscroll(");
        n.get("children")
            .and_then(Value::as_array)
            .and_then(|children| children.iter().find_map(|c| walk(c, x - sx, y - sy, tag)))
    }
    if let Some(windows) = tree.as_array() {
        for win in windows {
            if win.get("overlay").is_some() {
                continue;
            }
            if let Some(root) = win.get("root")
                && let Some(rect) = walk(root, 0.0, 0.0, tag)
            {
                return Some(rect);
            }
        }
        None
    } else {
        walk(tree, 0.0, 0.0, tag)
    }
}

fn find_tag_inside_screen(
    tree: &Value,
    tag: &str,
    container: (f32, f32, f32, f32),
) -> Option<(f32, f32, f32, f32)> {
    fn walk(
        n: &Value,
        ax: f32,
        ay: f32,
        tag: &str,
        container: (f32, f32, f32, f32),
    ) -> Option<(f32, f32, f32, f32)> {
        if let Some(arr) = n.as_array() {
            return arr
                .iter()
                .find_map(|child| walk(child, ax, ay, tag, container));
        }
        let (x, y) = match n.get("pos").and_then(Value::as_array) {
            Some(p) if p.len() >= 2 => (
                ax + p[0].as_f64().unwrap_or(0.0) as f32,
                ay + p[1].as_f64().unwrap_or(0.0) as f32,
            ),
            _ => (ax, ay),
        };
        if n.get("tag").and_then(Value::as_str) == Some(tag) {
            let (w, h) = match n.get("size").and_then(Value::as_array) {
                Some(s) if s.len() >= 2 => (
                    s[0].as_f64().unwrap_or(0.0) as f32,
                    s[1].as_f64().unwrap_or(0.0) as f32,
                ),
                _ => (0.0, 0.0),
            };
            let (cx, cy) = rect_center((x, y, w, h));
            if cx >= container.0
                && cx <= container.0 + container.2
                && cy >= container.1
                && cy <= container.1 + container.3
            {
                return Some((x, y, w, h));
            }
        }
        let mod_str = n.get("mod").and_then(Value::as_str).unwrap_or("");
        let sx = parse_scroll_token(mod_str, "hscroll(");
        let sy = parse_scroll_token(mod_str, "vscroll(");
        n.get("children")
            .and_then(Value::as_array)
            .and_then(|children| {
                children
                    .iter()
                    .find_map(|c| walk(c, x - sx, y - sy, tag, container))
            })
    }
    if let Some(windows) = tree.as_array() {
        for win in windows {
            if win.get("overlay").is_some() {
                continue;
            }
            if let Some(root) = win.get("root")
                && let Some(rect) = walk(root, 0.0, 0.0, tag, container)
            {
                return Some(rect);
            }
        }
        None
    } else {
        walk(tree, 0.0, 0.0, tag, container)
    }
}

fn rect_center(rect: (f32, f32, f32, f32)) -> (f32, f32) {
    (rect.0 + rect.2 / 2.0, rect.1 + rect.3 / 2.0)
}

fn sem_rect(node: &Value) -> Option<(f32, f32, f32, f32)> {
    let bounds = node.get("bounds")?.as_array()?;
    Some((
        bounds.first()?.as_f64()? as f32,
        bounds.get(1)?.as_f64()? as f32,
        bounds.get(2)?.as_f64()? as f32,
        bounds.get(3)?.as_f64()? as f32,
    ))
}

fn find_sem_by_name(sem: &Value, target: &str) -> Option<(f32, f32, f32, f32)> {
    let mut found = None;
    walk_main_and_overlays(sem, &mut |node| {
        if found.is_none() && node.get("name").and_then(Value::as_str) == Some(target) {
            found = sem_rect(node);
        }
    });
    found
}

fn find_overlay_sem_by_name(sem: &Value, target: &str) -> Option<(f32, f32, f32, f32)> {
    let overlays = sem.get("overlays")?.as_array()?;
    for overlay in overlays {
        let origin = overlay.get("screen").and_then(Value::as_array);
        let ox = origin.and_then(|o| o.first()).and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let oy = origin.and_then(|o| o.get(1)).and_then(Value::as_f64).unwrap_or(0.0) as f32;
        if let Some(tree) = overlay.get("tree").and_then(Value::as_array) {
            let mut found = None;
            for node in tree {
                walk_nodes(node, &mut |n| {
                    if found.is_none() && n.get("name").and_then(Value::as_str) == Some(target) {
                        if let Some((x, y, w, h)) = sem_rect(n) {
                            found = Some((ox + x, oy + y, w, h));
                        }
                    }
                });
            }
            if found.is_some() {
                return found;
            }
        }
    }
    None
}

fn is_zero_axis_range(val: Option<&Value>) -> bool {
    let Some(obj) = val.and_then(Value::as_object) else {
        return false;
    };
    obj.get("value").and_then(Value::as_f64) == Some(0.0)
        && obj.get("maxValue").and_then(Value::as_f64) == Some(0.0)
        && obj.get("reverseScrolling").and_then(Value::as_bool) == Some(false)
}

fn scroll_tag_into_view(app: &mut UiTest, tag: &str) -> (f32, f32, f32, f32) {
    for _ in 0..30 {
        if let Some(tree) = app.tree()
            && let Some(rect) = find_tag_screen(&tree, tag)
        {
            let (cx, cy) = rect_center(rect);
            if rect.1 >= 70.0 && rect.1 + rect.3 <= app.height - 20.0 && cx > 0.0 && cy > 0.0 {
                return rect;
            }
            let dy = if rect.1 < 70.0 { 240.0 } else { -240.0 };
            app.move_to(app.width / 2.0, app.height / 2.0);
            app.scroll(dy);
        } else {
            app.move_to(app.width / 2.0, app.height / 2.0);
            app.scroll(-240.0);
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let tree = app.tree().expect("debug tree");
    find_tag_screen(&tree, tag)
        .unwrap_or_else(|| panic!("could not find scrolled tag `{tag}`"))
}

fn luma(px: (u8, u8, u8, u8)) -> f32 {
    0.299 * px.0 as f32 + 0.587 * px.1 as f32 + 0.114 * px.2 as f32
}

#[test]
fn date_picker_semantics_and_year_panel_pane_title() {
    let mut app = UiTest::launch("date_picker");
    app.expect_text("DatePickerDialog");

    let sem = app.semantics().expect("semantics snapshot");
    let mut has_zero_h = false;
    let mut has_zero_v = false;
    walk_main_and_overlays(&sem, &mut |node| {
        if is_zero_axis_range(node.get("horizontalScrollAxisRange")) {
            has_zero_h = true;
        }
        if is_zero_axis_range(node.get("verticalScrollAxisRange")) {
            has_zero_v = true;
        }
    });
    assert!(has_zero_h, "DatePicker month LazyRow must publish 0..0 horizontalScrollAxisRange");
    assert!(has_zero_v, "DateRangePicker month LazyColumn must publish 0..0 verticalScrollAxisRange");

    let menu_rect = scroll_tag_into_view(&mut app, "dp-year-menu");
    let (mx, my) = rect_center(menu_rect);
    app.click(mx, my);
    let found_pane = app.semantics_until(Duration::from_secs(4), |sem| {
        let mut found = false;
        walk_main_and_overlays(sem, &mut |node| {
            if node.get("paneTitle").and_then(Value::as_str) == Some("Year picker visible") {
                found = true;
            }
        });
        found
    });
    assert!(
        found_pane.is_some_and(|sem| {
            let mut found = false;
            walk_main_and_overlays(&sem, &mut |node| {
                if node.get("paneTitle").and_then(Value::as_str) == Some("Year picker visible") {
                    found = true;
                }
            });
            found
        }),
        "opening dp-year-menu must publish paneTitle = \"Year picker visible\""
    );
}

#[test]
fn date_picker_theme_and_direction_switches_keep_tree_intact() {
    let mut app = UiTest::launch("date_picker");
    app.expect_text("DatePickerDialog");

    let sem = app.semantics().expect("semantics snapshot");
    let settings_rect = find_sem_by_name(&sem, "Settings").expect("Settings icon button");
    let (sx, sy) = rect_center(settings_rect);
    app.click(sx, sy);

    // Wait until the bottom sheet slide-up animation finishes settling before clicking options.
    let mut prev: Option<(f32, f32, f32, f32)> = None;
    let settle_deadline = Instant::now() + Duration::from_secs(4);
    let mut stable_ticks = 0u32;
    while Instant::now() < settle_deadline {
        if let Some(sem) = app.semantics()
            && let Some(rect) = find_overlay_sem_by_name(&sem, "Light")
        {
            if prev.is_some_and(|p| (p.1 - rect.1).abs() < 0.5) {
                stable_ticks += 1;
                if stable_ticks >= 3 {
                    break;
                }
            } else {
                stable_ticks = 0;
            }
            prev = Some(rect);
        }
        std::thread::sleep(Duration::from_millis(80));
    }

    let click_setting = |app: &mut UiTest, label: &str| {
        let sem = app.semantics().expect("semantics while settings sheet open");
        let rect = find_overlay_sem_by_name(&sem, label)
            .unwrap_or_else(|| panic!("setting `{label}` not found in overlay semantics"));
        let (x, y) = rect_center(rect);
        app.click(x, y);
        std::thread::sleep(Duration::from_millis(120));
    };

    click_setting(&mut app, "Dark");
    let dark_sample = app.pixel_at_logical(30.0, 200.0).expect("dark background pixel");

    click_setting(&mut app, "Light");
    let mut last_px = None;
    let deadline = Instant::now() + Duration::from_secs(4);
    let switched = loop {
        app.refresh();
        last_px = app.pixel_at_logical(30.0, 200.0);
        let still_has_cards = app.all_texts().iter().any(|t| t.contains("DatePickerDialog"));
        if still_has_cards && last_px.is_some_and(|px| luma(px) > luma(dark_sample) + 60.0) {
            break true;
        }
        if Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(
        switched,
        "theme switch failed: dark={dark_sample:?} (luma={:.1}) last_light={last_px:?} overlays={:?}",
        luma(dark_sample),
        app.overlay_texts()
    );

    // Exercise Auto -> Light -> RTL -> LTR so the ctx.key relative counter fix stays guarded.
    for option in ["Auto", "Light", "RTL", "LTR"] {
        click_setting(&mut app, option);
    }
    app.expect_text("DatePickerDialog");
    app.expect_tag("dp-docked");
}

#[test]
fn date_range_picker_selects_range_and_validates_invalid_input() {
    let mut app = UiTest::launch("date_picker");
    app.expect_text("DatePickerDialog");

    let start_day = scroll_tag_into_view(&mut app, "drp-day-2024-03-12");
    let (sx, sy) = rect_center(start_day);
    app.click(sx, sy);
    std::thread::sleep(Duration::from_millis(120));
    let end_day = scroll_tag_into_view(&mut app, "drp-day-2024-03-18");
    let (ex, ey) = rect_center(end_day);
    app.click(ex, ey);

    let mut saw_readout = String::new();
    let deadline = Instant::now() + Duration::from_secs(3);
    let ok = loop {
        app.refresh();
        if let Some(line) = app.all_texts().into_iter().find(|t| t.contains(" - ")) {
            saw_readout = line;
            if saw_readout.contains("Mar 12, 2024") && saw_readout.contains("Mar 18, 2024") {
                break true;
            }
        }
        if Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(
        ok,
        "expected Mar 12, 2024 - Mar 18, 2024 after clicking ({sx:.1},{sy:.1}) start_rect={start_day:?} and ({ex:.1},{ey:.1}) end_rect={end_day:?}; saw readout={saw_readout:?}"
    );

    let picker_rect = scroll_tag_into_view(&mut app, "drp-picker");
    let tree = app.tree().expect("debug tree");
    let toggle_rect = find_tag_inside_screen(&tree, "date-picker-mode-toggle", picker_rect)
        .expect("DateRangePicker mode toggle inside drp-picker");
    let (tx, ty) = rect_center(toggle_rect);
    app.click(tx, ty);

    app.expect_eventually_timeout("dual range inputs appear", Duration::from_secs(3), |app| {
        if let Some(tree) = app.tree() {
            find_tag_screen(&tree, "date-range-start-input-field").is_some()
                && find_tag_screen(&tree, "date-range-end-input-field").is_some()
        } else {
            false
        }
    });

    let tree = app.tree().expect("debug tree");
    let start_field = find_tag_screen(&tree, "date-range-start-input-field")
        .expect("start input field rect");
    let (fx, fy) = rect_center(start_field);
    app.click(fx, fy);
    for _ in 0..10 {
        app.key("Backspace");
    }
    app.type_text("99992024");

    app.expect_eventually_timeout("invalid range input shows error message", Duration::from_secs(3), |app| {
        app.refresh();
        app.all_texts().iter().any(|t| {
            t.contains("Date does not match expected pattern")
                || t.contains("Invalid date range input")
        })
    });
}