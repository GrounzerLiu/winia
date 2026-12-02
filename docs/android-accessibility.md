# Android accessibility bridge

Status: the semantics tree is served to Android accessibility services through a
`AccessibilityNodeProvider`. Read path verified on a device; the action path is wired and unit-tested
but has not been driven by a real service yet (see §6).

## 1. How it fits together

```text
frame loop ──► semantics::publish(window)      (already existed for UIA)
                    │
                    ▼
      semantics::android::snapshot_json        flat JSON: path, id, bounds, name, class, flags
                    │  JNI (platform/android/accessibility.rs)
                    ▼
  com.winia.WiniaAccessibility.Provider        AccessibilityNodeInfo per virtual view id
```

Android asks for one node at a time, so the bridge publishes the whole window as a flat document and
the Java side indexes it. Nodes are addressed by their semantic PATH (`"2.0"`), which is what
`WindowSemantics::resolve` takes. The virtual view id is a 31-bit hash of that path: stable while the
tree's shape is, nonzero (zero is `View.NO_ID`), and the path — not the id — is what an action sends
back, so a click cannot land on a node that moved between the query and the action.

## 2. Rust side

`semantics/android.rs` holds the decision logic and is host-testable:

- `snapshot_json(&WindowSemantics) -> String` — every main-tree node, then overlays, with bounds in
  physical pixels (`logical * scale_factor`);
- `action_for(path, code, index) -> Option<(window_id, UiAction)>` — resolves the path against the
  published snapshot;
- `fingerprint(&WindowSemantics) -> u64` — hashes names, roles, clickability, focus and shape, so a
  moved bound does not count as a content change.

`platform/android/accessibility.rs` is only JNI: `nativeSnapshot`, `nativeAction`, `nativeFingerprint`.
Actions go through `semantics::request_action`, which wakes the loop, so no application code runs on
the accessibility thread.

## 3. Java side

`com.winia.WiniaAccessibility.attach(activity)` is called from `WiniaActivity.onCreate`. It sets an
`AccessibilityDelegate` on the content view and returns a provider that:

- answers `HOST_VIEW_ID` with a `ViewGroup` root whose children are the top-level paths;
- builds one `AccessibilityNodeInfo` per node: class from the role (Button, CheckBox, Switch,
  RadioButton, TabWidget, ImageView, ProgressBar, Dialog, Spinner, View), content description from the
  name, screen bounds from the host's position plus the snapshot's physical bounds, and the flags
  (enabled, clickable, focusable, focused, selected, checkable/checked, scrollable);
- adds `ACTION_CLICK` only when the node is clickable, plus `ACTION_ACCESSIBILITY_FOCUS` / `ACTION_FOCUS`;
- maps `ACTION_CLICK` → invoke, focus actions → focus, and returns false for anything else;
- implements `findAccessibilityNodeInfosByText` and `findFocus`.

A 250 ms poll sends `TYPE_WINDOW_CONTENT_CHANGED` when the fingerprint changes, and only while
`AccessibilityManager.isEnabled()` — an app with no service connected does no work.

## 4. Limits

- One window: the snapshot is the first published one (Android has one window).
- No `ACTION_SET_TEXT`, no scroll-forward/backward mapping (scroll-to-index exists in the Rust enum,
  the provider does not translate the Android actions yet).
- Live regions are not announced; only content-changed events are sent.
- Bounds assume the content view starts at the window origin (true for the GameActivity surface).

## 5. Implementation notes

- The pure half lives in `semantics::android`, NOT under `platform/android`, because that module is
  `cfg(target_os = "android")`: keeping it host-visible is what lets the tests run in CI.
- `JString::try_to_string(env)` is the jni 0.22 API; `nativeSnapshot` returns through
  `EnvUnowned::with_env(...).resolve::<ThrowRuntimeExAndDefault>()`.

## 6. Verification

```text
cargo test -p winia --lib semantics::android
  a_path_has_a_stable_nonzero_id
  the_snapshot_lists_children_by_path_and_scales_the_bounds
  paths_parse_and_unknown_actions_are_rejected
  the_fingerprint_changes_with_the_names_but_not_with_a_moved_bound
```

On the device (PLQ110, `com.example.winia_android`), `adb shell uiautomator dump` shows the
virtual nodes with their names and bounds (§7 records the run).

## 7. Device run

PLQ110 (`com.example.winia_android`, a probe app with two texts and a button), installed with
`winia build --target android --abi arm64-v8a` and read with `adb exec-out uiautomator dump /dev/tty`:

```text
android.view.ViewGroup  desc=                     click=false [0,0][1272,2800]
android.widget.TextView desc= detected: [zh-CN]   click=false [84,225][515,278]
android.widget.TextView desc= greeting: 你好       click=false [84,278][413,331]
android.widget.Button   desc= Click me            click=true  [84,344][459,484]
android.widget.TextView desc= after the button    click=false [84,498][476,551]
```

The bounds are the logical ones times the device density (3.5). The provider must be attached to the
window's DECOR view, not the content frame or the SurfaceView — with either of those uiautomator never
descended into the virtual children (the surface is a leaf View, so its provider is queried only by the
app's own content-changed events).

Actions were exercised with a self-test the probe app runs on
`am start ... --ez winia_a11y_self_test true`: `WiniaAccessibility.performAction("2", ACTION_INVOKE)`
reaches the button's `on_click` through the same queue a service uses:

```text
I WiniaA11yTest: queued=true
I RustStdoutStderr: [a11y-probe] button clicked
```

The self-test lives in the probe app's `MainActivity`, not in the framework.
