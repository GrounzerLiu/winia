//! The Android accessibility tree, in the form the Java provider consumes.
//!
//! Android asks for one node at a time (`createAccessibilityNodeInfo`), so the bridge publishes the
//! whole window as flat JSON and Java builds the `AccessibilityNodeInfo`s from it. Keeping the
//! serialization here — away from the JNI entry points — means it can be tested on the host: the JNI
//! module only moves strings and integers.
//!
//! Nodes are addressed by their semantic PATH (`"2.0"`), which is what [`WindowSemantics::resolve`]
//! takes; the virtual view id the provider hands out is a hash of that path, so it stays stable while
//! the tree's shape does.

use super::{SemanticsNode, SemanticsRole, UiAction, WindowSemantics};

/// `performAction` codes the Java side sends. They are part of the Java ↔ Rust contract.
pub const ACTION_INVOKE: i32 = 1;
pub const ACTION_FOCUS: i32 = 2;
pub const ACTION_SCROLL_TO_INDEX: i32 = 3;

/// The virtual view id of a path: a stable 31-bit hash, never zero (zero is `View.NO_ID`).
pub fn virtual_id(path: &[usize]) -> i64 {
    let mut hash: u32 = 0x811c9dc5;
    for index in path {
        hash ^= *index as u32;
        hash = hash.wrapping_mul(0x01000193);
    }
    (hash & 0x7fff_ffff).max(1) as i64
}

fn path_string(path: &[usize]) -> String {
    path.iter()
        .map(|index| index.to_string())
        .collect::<Vec<_>>()
        .join(".")
}

fn role_class(node: &SemanticsNode) -> &'static str {
    let role = node.role;
    match role {
        Some(SemanticsRole::Button) => "android.widget.Button",
        Some(SemanticsRole::Checkbox) => "android.widget.CheckBox",
        Some(SemanticsRole::Switch) => "android.widget.Switch",
        Some(SemanticsRole::RadioButton) => "android.widget.RadioButton",
        Some(SemanticsRole::Tab) => "android.widget.TabWidget",
        Some(SemanticsRole::Image) => "android.widget.ImageView",
        Some(SemanticsRole::ProgressBar) => "android.widget.ProgressBar",
        Some(SemanticsRole::Dialog) => "android.app.Dialog",
        Some(SemanticsRole::DropdownList) => "android.widget.Spinner",
        Some(SemanticsRole::TextField) => "android.widget.EditText",
        // A named element with no role is text: readers announce it, and TextView is what an
        // Android client expects for that.
        None if node.name.is_some() => "android.widget.TextView",
        None => "android.view.View",
    }
}

fn node_json(node: &SemanticsNode, path: &[usize], scale: f32) -> serde_json::Value {
    let id = virtual_id(path);
    let children: Vec<serde_json::Value> = node
        .children
        .iter()
        .enumerate()
        .map(|(index, _)| {
            let mut child = path.to_vec();
            child.push(index);
            serde_json::Value::from(virtual_id(&child))
        })
        .collect();
    let (x, y, width, height) = node.bounds;
    serde_json::json!({
        "id": id,
        "path": path_string(path),
        "children": children,
        "name": node.name.clone(),
        "class": role_class(node),
        "bounds": [x * scale, y * scale, width * scale, height * scale],
        "clickable": node.clickable,
        "enabled": node.state.enabled_value().unwrap_or(true),
        "focusable": true,
        "focused": node.focused,
        "selected": node.state.selected_value().unwrap_or(false),
        "checkable": node.role == Some(SemanticsRole::Checkbox)
            || node.role == Some(SemanticsRole::Switch)
            || node.role == Some(SemanticsRole::RadioButton),
        "checked": matches!(node.state.checked_value(), Some(crate::selection::ToggleableState::On)),
        "scrollable": node.collection.is_some() || node.scroll_to_index.is_some(),
        "paneTitle": node.pane_title.clone(),
        "text": node.state.editable_text_value(),
        "editable": node
            .state
            .editable_text_value()
            .is_some()
            && !node.state.read_only_value().unwrap_or(false),
        "readonly": node.state.read_only_value().unwrap_or(false),
    })
}

fn collect(node: &SemanticsNode, path: &[usize], scale: f32, out: &mut Vec<serde_json::Value>) {
    out.push(node_json(node, path, scale));
    for (index, child) in node.children.iter().enumerate() {
        let mut child_path = path.to_vec();
        child_path.push(index);
        collect(child, &child_path, scale, out);
    }
}

/// The whole window as JSON: every element with its path, children and bounds in physical pixels.
pub fn snapshot_json(window: &WindowSemantics) -> String {
    let scale = window.scale_factor.max(0.01);
    let mut nodes = Vec::new();
    for (index, node) in window.main.iter().enumerate() {
        collect(node, &[index], scale, &mut nodes);
    }
    for overlay in &window.overlays {
        let base = window.main.len();
        for (index, node) in overlay.nodes.iter().enumerate() {
            collect(node, &[base + index], scale, &mut nodes);
        }
    }
    serde_json::json!({
        "fingerprint": fingerprint(window),
        "scale": scale,
        "window": [window.window_size.0 * scale, window.window_size.1 * scale],
        "nodes": nodes,
    })
    .to_string()
}

/// A hash of the tree's names, roles and shape: the provider sends a content-changed event when it
/// changes, and nothing when a drag only moved a bound.
pub fn fingerprint(window: &WindowSemantics) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    fn mix(hash: &mut u64, value: u64) {
        *hash ^= value;
        *hash = hash.wrapping_mul(0x100000001b3);
    }
    fn walk(node: &SemanticsNode, hash: &mut u64) {
        mix(hash, node.node_id);
        mix(
            hash,
            node.role.map(|role| role.name().len() as u64).unwrap_or(0),
        );
        for byte in node.role.map(|role| role.name()).unwrap_or("").bytes() {
            mix(hash, byte as u64);
        }
        for byte in node.name.as_deref().unwrap_or("").bytes() {
            mix(hash, byte as u64);
        }
        mix(hash, node.clickable as u64);
        mix(hash, node.focused as u64);
        mix(hash, node.children.len() as u64);
        for child in &node.children {
            walk(child, hash);
        }
    }
    for node in &window.main {
        walk(node, &mut hash);
    }
    for overlay in &window.overlays {
        mix(&mut hash, overlay.nodes.len() as u64);
        for node in &overlay.nodes {
            walk(node, &mut hash);
        }
    }
    hash
}

fn parse_path(path: &str) -> Option<Vec<usize>> {
    if path.is_empty() {
        return Some(Vec::new());
    }
    path.split('.').map(|part| part.parse().ok()).collect()
}

/// The action a provider request means, resolved against the currently published tree.
pub fn action_for(path: &str, action: i32, index: i32) -> Option<(u64, UiAction)> {
    let path = parse_path(path)?;
    let (window_id, window) = super::published_any()?;
    let (node, _origin) = window.resolve(&path)?;
    let action = match action {
        ACTION_INVOKE => UiAction::Invoke(node.node_id),
        ACTION_FOCUS => UiAction::Focus(node.node_id),
        ACTION_SCROLL_TO_INDEX => UiAction::ScrollToIndex {
            node: Some(node.node_id),
            index: index.max(0) as usize,
        },
        _ => return None,
    };
    Some((window_id, action))
}

#[cfg(test)]
mod tests {
    use super::SemanticsNode;
    use super::*;

    fn leaf(name: &str, bounds: (f32, f32, f32, f32)) -> SemanticsNode {
        SemanticsNode {
            node_id: bounds.0 as u64 + 1,
            role: Some(SemanticsRole::Button),
            name: Some(name.to_owned()),
            state: Default::default(),
            actions: Vec::new(),
            clickable: true,
            focused: false,
            live_region: Default::default(),
            selectable_group: false,
            collection: None,
            collection_item: None,
            scroll_to_index: None,
            index_for_key: None,
            pane_title: None,
            horizontal_scroll_axis_range: None,
            vertical_scroll_axis_range: None,
            bounds,
            children: Vec::new(),
        }
    }

    #[test]
    fn a_path_has_a_stable_nonzero_id() {
        let id = virtual_id(&[0]);
        assert_ne!(id, 0);
        assert_eq!(id, virtual_id(&[0]), "the same path yields the same id");
        assert_ne!(id, virtual_id(&[0, 1]));
    }

    #[test]
    fn the_snapshot_lists_children_by_path_and_scales_the_bounds() {
        let mut parent = leaf("parent", (0.0, 0.0, 100.0, 50.0));
        parent.children = vec![leaf("child", (10.0, 10.0, 20.0, 20.0))];
        let window = WindowSemantics {
            main: vec![parent],
            overlays: Vec::new(),
            window_size: (200.0, 100.0),
            scale_factor: 2.0,
        };
        let value: serde_json::Value = serde_json::from_str(&snapshot_json(&window)).unwrap();
        let nodes = value["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), 2, "parent then child");
        assert_eq!(nodes[0]["path"], "0");
        assert_eq!(nodes[1]["path"], "0.0");
        assert_eq!(
            nodes[0]["children"][0], nodes[1]["id"],
            "the child id links up"
        );
        assert_eq!(nodes[1]["bounds"][2], 40.0, "20 logical px at scale 2");
        assert_eq!(nodes[0]["class"], "android.widget.Button");
    }

    #[test]
    fn paths_parse_and_unknown_actions_are_rejected() {
        assert_eq!(parse_path("0"), Some(vec![0]));
        assert_eq!(parse_path("2.1.0"), Some(vec![2, 1, 0]));
        assert_eq!(parse_path(""), Some(Vec::new()));
        assert_eq!(parse_path("x"), None);
        assert!(action_for("0", 99, 0).is_none(), "an unknown action code");
    }

    #[test]
    fn the_fingerprint_changes_with_the_names_but_not_with_a_moved_bound() {
        let window = WindowSemantics {
            main: vec![leaf("one", (0.0, 0.0, 10.0, 10.0))],
            overlays: Vec::new(),
            window_size: (100.0, 100.0),
            scale_factor: 1.0,
        };
        let before = fingerprint(&window);
        let mut moved = window.clone();
        moved.main[0].bounds = (40.0, 40.0, 10.0, 10.0);
        assert_eq!(
            before,
            fingerprint(&moved),
            "a moved bound is not a content change"
        );
        let mut renamed = window.clone();
        renamed.main[0].name = Some("two".to_owned());
        assert_ne!(before, fingerprint(&renamed), "a new name is");
    }
}
