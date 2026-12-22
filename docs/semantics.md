# Semantics (accessibility)

> Status: **the model, a debug consumer, and the Windows UI Automation bridge are in.**
> Companion to `docs/semantics-gap.md`, which is the original analysis of why this was hard and what
> it would take — its "do it when a consumer exists" recommendation is what this slice follows.

## What exists

`winia::semantics` resolves what a node *is* into a tree, at query time, from a modifier element:

```rust
Modifier::new().semantics(
    SemanticsConfig::new()
        .role(SemanticsRole::Tab)
        .state(SemanticsState::new().selected(true)),
)
```

- `semantics_tree(nodes, root) -> Vec<SemanticsNode>` walks one composer's arena (main tree or an
  overlay's) and returns the elements.
- Each `SemanticsNode` carries `role`, `name`, `state`, `clickable`, `focused` and absolute `bounds`,
  so a consumer can address an element by id without hit-testing.
- `click_node_by_id(nodes, id)` fires the element's click action — the primitive a platform bridge's
  Invoke pattern needs.
- `semantics_json(...)` is the debug-channel form; the debug server answers `sem` with it (stdin and
  WebSocket, prefix `SEMANTICS:`), and `winia/tests/ui/mod.rs` exposes `UiTest::semantics()`.

### Two rules do most of the work

1. **A node that claims its subtree absorbs it.** A click target claims automatically (Compose's
   `clickable` does the same inside foundation), and a component that IS one control declares
   `merge_descendants(true)` — a *disabled* button has no clickable, so without the explicit claim its
   label would hang under it as a child instead of naming it. The absorbed subtree's role and state
   fill in only what the claiming node left open, so a clickable row wrapping a switch reports both
   the click and the switch's checked state.
2. **A node that declares nothing and claims nothing is transparent.** A `Column` never appears
   between a panel and its buttons.

Declarations along one modifier chain merge by position: a later field wins, an earlier one fills the
gaps. That is why components declare before appending the caller's modifier —
`modifier.semantics(role).then(user_modifier)` — so a caller adding a content description keeps the
role.

### What the components declare

| Component | role | state |
|---|---|---|
| `Button`, `IconButton`, `FloatingActionButton` (and Extended) | `Button` | `enabled` |
| `TriStateCheckbox` | `Checkbox` | `checked` (off / on / indeterminate) |
| `Switch` | `Switch` | `checked`, `enabled` |
| `RadioButton` | `RadioButton` | `selected`, `enabled` |
| `SegmentedButton` | `RadioButton` (single-choice) / `Checkbox` (toggleable) | `selected` / `checked` |
| `Tab` | `Tab` | `selected`, `enabled` |
| `Icon`, `Image` | `Image` | — |
| `LinearProgressIndicator`, `CircularProgressIndicator` (and the wavy pair) | `ProgressBar` | `progress(current, min, max)` when determinate |
| `LoadingIndicator` | `ProgressBar` | — (a spinner has no value) |
| `Snackbar` | *(none — a message)* | `live_region(Polite)` |
| `ExposedDropdownMenuBox` (primary anchor) | `DropdownList` | — (the field it heads carries the value) |
| `ExposedDropdownMenuBox` (secondary anchor) | `Button` | `expanded` |
| `Text`, `RichText` | *(none — a name and no role)* | — |
| `TextField` | `TextField` | `editable_text`, `read_only`, `enabled`, `error` |
| `DatePicker` / `DockedDatePicker` (day, year, month cells) | `Button` | `selected`, `enabled`, `merge_descendants` |
| `DatePicker` / `DockedDatePicker` (month/year menu button) | `Button` | `enabled`, `live_region(Polite)`, `merge_descendants` |
| `DatePicker` (header headline) | *(none — a readout)* | `live_region(Polite)`, `content_description` |
| `DatePicker` (weekday label cell) | *(none — a label)* | `clear_and_set_semantics`, `content_description` |
| `DatePicker` (months `LazyRow`) | *(collection)* | `collection`, `scroll_to_index`, `index_for_key`, `horizontal_scroll_axis_range(0..0)` |
| `DatePicker` / `DockedDatePicker` (year panel) | *(pane)* | `pane_title("Year picker visible")` |
| `DateRangePicker` (day cells) | `Button` | `selected`, `enabled`, `merge_descendants`, range prefix in `content_description` |
| `DateRangePicker` (header headline) | *(none — a readout)* | `live_region(Polite)`, `content_description` |
| `DateRangePicker` (months `LazyColumn`) | *(collection)* | `collection`, `scroll_to_index`, `index_for_key`, `vertical_scroll_axis_range(0..0)` |
| `LazyColumn` / `LazyRow` | *(collection)* | `collection`, `scroll_to_index`, `index_for_key`, `vertical_scroll_axis_range` / `horizontal_scroll_axis_range` (snapshotted via `.peek()`) |

A progress bar reports its **value**, not just its role: `UIA_RangeValue` with `value`/`min`/`max`
and `IsReadOnly` true (progress is reported, not set). Only a determinate bar has one — an
indeterminate bar announces itself as a progress bar and no percentage, because "in progress" and
"0 percent" are different things a screen reader must not conflate.

A text field reports its **value**, not just its role: the editable text (for a masked field, the
mask) plus `read_only`. UIA gets an Edit control with the Value pattern — reading returns the text,
`SetValue` queues the same `SetText` action the debug channel uses, and a read-only field answers
`UIA_E_NOTSUPPORTED` rather than pretending the text changed. The field merges its subtree, so its
label names the edit box; prefix/suffix/placeholder text and the icons are removed from the tree
(`clear_and_set_semantics`) so they cannot leak into that name.

`Icon::content_description` / `Image::content_description` used to be inert parameters ("winia has no
semantics tree — reserved", as the old comment said); they now name the element, and an image or icon
**without** a description stays out of the tree entirely — decorative, not "announced as empty", which
is Compose's distinction too.

## Deliberate differences from Compose

| Compose | winia | why |
|---|---|---|
| A merged tree **and** an unmerged one | one merged tree | The merged tree is what a screen reader consumes; the unmerged one exists for tests that want the raw declarations. Adding it is mechanical once something needs it. |
| `SemanticsPropertyKey` set (hundreds, custom keys) | role, name, state, click | An API that grows to fit real consumers beats one copied whole from a surface with no consumer here. |
| `SemanticsActions` incl. `SetProgress`, `ScrollBy`, `SetText` | click and `SetText` | Each action needs a platform pattern behind it; click (Invoke) and `SetText` (Value) are wired end to end. `SetProgress` and `ScrollBy` have no platform pattern yet. |
| A masked field's `EditableText` is the raw text | the mask is announced | A desktop UIA client is a different audience from TalkBack on a phone: reading a password back to any assistive process that asks for the Value is a leak, and the mask is what the screen shows. |
| `customActions` | `SemanticsConfig::custom_action(label, f)` — listed on the tree node and invokable | The Windows bridge still exposes only Invoke: UIA has no generic custom-action pattern. |
| `ScrollAxisRange(() -> Float, () -> Float, Boolean)` | `ScrollAxisRange { value, max_value, reverse_scrolling }` | Snapshotted when semantics is declared/built (using `.peek()` in `LazyList` so scroll stays paint-only). Non-finite values sanitize to `0.0`. |
| `paneTitle` | `SemanticsConfig::pane_title` (`paneTitle` in debug & Android JSON) | Year panel consumes raw pointer events via `.on_pointer_event(|_| true)` instead of `.clickable(|| {})`, so year buttons stay navigable descendants under the `pane_title` node (matching Compose `DatePicker.kt:1695`). |
| Collections (`collectionInfo`, `indexForKey`), `heading`, `traversalIndex` | `collection_info` / `collection_item_info` / `index_for_key_action` declared, resolved into the tree and the debug JSON; the lazy lists set them | A reader can announce "row 3 of 200", skip by position, and find an item's index by key after the data changed. `heading` and `traversalIndex` are still absent: nothing needs them. |
| `clearAndSetSemantics` | `Modifier::clear_and_set_semantics(config)` — replaces the declaration and hides the subtree | Implemented; an empty block hides the node (Compose's "invisible to the user"). The clickable flag is still taken from the modifier chain (Compose would drop it unless the block declares its own onClick action, which winia's config cannot express yet). |
| `ContentDescription` and `Text` are separate properties | one `name` | One field until a consumer needs the distinction, which is what a screen reader's Name property resolves to anyway. |
| Semantics merge during composition into a `SemanticsConfiguration` | merged at read time from the modifier chain | winia's modifier is plain data read per query; nothing has to be kept in sync. |

Dead ends kept from the analysis: `docs/semantics-gap.md`.

## Collections

A one-dimensional list is a collection of `n` items, so the model carries Compose's two declarations:

```rust
SemanticsConfig::new().collection_info(CollectionInfo::rows(200))        // the list
SemanticsConfig::new().collection_item_info(CollectionItemInfo::new(3))  // one row
```

`CollectionInfo` keeps Compose's row/column pair (a grid uses both; a lazy list fills one and leaves
the other at zero, so `len()` is the item count on the axis the collection runs on). A collection
declaration makes a node an element of its own — the plain "declares nothing is transparent" rule
would otherwise drop a list whose only statement is its item count — and it keeps its children, so a
row's content stays readable under its position. The item position merges like every other field: a
caller that restates it wins, saying nothing keeps the component's.

The lazy lists declare both ends (`layout/lazy/list.rs`): the list node declares
`CollectionInfo::rows(total)` for a `LazyColumn` / `::columns(total)` for a `LazyRow`, and each
composed row declares its own index, so a reader turns the pair into "row 3 of 200". Composed-but-
off-screen prefetch rows are in the tree too — the platform filters by bounds, as it does for any
other clipped element.

The debug channel's `sem` command resolves the tree for the app's window (`0` means "the app's own
window", like every other debug command — reading the published snapshot), and
`tests/ui_lazy_test.rs` asserts the collections straight off a running window.

### ScrollToIndex

Compose's `ScrollToIndex` is the one accessibility action that takes an ARGUMENT, so it is a type of
its own rather than a `custom_action` with a faked closure:

```rust
SemanticsConfig::new().scroll_to_index_action(move |index| state.scroll_to_item(index, 0.0))
```

A node that declares only this action is still an element (the "declares nothing is transparent" rule
would otherwise drop a list whose only statement is "I can jump"). The tree carries it as
`SemanticsNode::scroll_to_index` and the debug JSON as `"scrollToIndex": true` — a capability flag,
because the closure is runtime state and what a client needs to know is whether asking would do
anything.

A bridge does not call it directly: UIA providers run on a thread the application does not control, so
they queue `UiAction::ScrollToIndex { node, index }` and the frame loop resolves the action off the
LIVE tree (a bridge's snapshot is one frame old) and invokes it. The debug channel reaches the same
queue with `si <index> [node]` — `node` omitted means "the window's first element that offers it",
which is what a test can use.

### IndexForKey

Compose's other argument-taking action: a key back to its index.

```rust
SemanticsConfig::new().index_for_key_action(move |key| key_source.get(&key).copied())
```

The lazy list wires it to the key → index map it builds every frame (`IntervalList::rebuild`), shared
behind an `Arc` so the closure captures a pointer, not a hundred thousand entries. A section without a
key factory uses its index as the key, so the lookup answers the index itself — the same rule the key
view follows everywhere else. Unlike ScrollToIndex it needs no dispatch: it is a pure query, so a
bridge (or a test) calls it directly on the node, and the tree reports `"indexForKey": true`.

Still absent: `heading`, `traversalIndex`, and the Windows bridge's item-container pattern — a UIA
client can read the collection and both capabilities, but no UIA pattern invokes them yet.

### Collections in the bridge

A collection reads as a UIA **List** and its rows as **List Items** — the control type follows the
declaration, not the role (a lazy row has no role, and "text" for every row never gets a client to
"row 3 of 200"). Each item offers **ScrollItemPattern**, and `ScrollIntoView()` queues
`UiAction::ScrollToIndex { node: <the collection's node id>, index: <the item's index> }`: the provider
never runs application code, and naming the collection means a window with several lists moves the
right one. The nearest ancestor that declares the action is resolved from the snapshot at query time —
a path-prefix walk, no store to keep in sync.

**Verified against a real UIA client** (PowerShell's `UIAutomationClient` against
`cargo run -p winia --example lazy_layout_demo --features accessibility`): the raw-view walk reports
`List 'RTL row'` with `ListItem` children carrying `patterns=ScrollItem`, and
`ScrollItemPattern.ScrollIntoView()` on item 4 jumps the list so that item lands inside the viewport
(`0@550 1@400 … 8@-650` before, `4@550` inside `[88,700]` after; the realized window grows from 9 to
13 items). Invoking the Settings button through `InvokePattern` opens the sheet the same way.

Two fixes came out of that run, both only visible with a real client:

- **A queued action did not wake the event loop.** `request_action` only pushed onto the queue; the
  loop drains it in `about_to_wait`, which needs an event. From a client, `ScrollIntoView` and
  `Invoke` therefore did nothing until the window was touched. `request_action` wakes the loop now,
  for every action (`Invoke`, `Focus`, `ScrollToIndex`).
- **A container with no name answered "not supported"**, so UIA fell back to concatenating its
  children's names and the list announced as "0 1 2 3 4 5 6 7 8". A container now answers an empty
  string, and the honest fix is for the caller to name the list — the demo does
  (`Modifier::semantics(SemanticsConfig::new().content_description("RTL row"))`), which is what
  Compose expects too.

Still missing on this side: **ItemContainerPattern** (`FindItemByProperty`), so a client can ask for an
item the list has not realized — today only the composed window is visible, which is why the probe
picks an off-screen but realized item.

## The Windows bridge (feature `accessibility`)

```bash
cargo build --example alert_dialog_example --features accessibility
# then, from any UIA client — Narrator, Inspect.exe, or the probe in tools/:
powershell -File tools/verify_uia.ps1 -ProcessName alert_dialog_demo -Invoke "Settings"
```

Off by default, and Windows-only: it needs the `windows` crate, and a plain build should not carry a
COM server it does not use. Off Windows (or without the feature) `crate::accessibility` is a no-op
module with the same two functions, so call sites in `app.rs` stay unconditional.

How it reaches a client:

1. `SetWindowSubclass` hooks the window procedure, because **winit does not forward `WM_GETOBJECT`**
   — and that message is the whole entry point.
2. The hook answers exactly one spelling of the request, `lParam == UiaRootObjectId`. Measured: also
   answering `OBJID_CLIENT` (the older MSAA convention) makes UIA accept the provider but never walk
   past the first element.
3. `UiaReturnRawElementProvider` hands UIA the provider; everything after that is COM calls into
   `IRawElementProviderSimple` / `_Fragment` / `_FragmentRoot`, served from the published snapshot.
4. Actions go back the other way: `IInvokeProvider::Invoke` and `IFragment::SetFocus` **queue** a
   `UiAction` instead of running application code, and the frame loop performs it
   (`consume_ui_actions` in `app.rs`), running the same callback a real click or Tab would. A provider
   is called at a moment the app does not control — it must not run a callback, and it must not block.

Things that are load-bearing, each of which was measured rather than assumed:

- **Providers are cached per `(window, path)`.** UIA compares the providers it gets back: an element it
  has already seen must come back as the same instance, or the walk collapses to a single child.
- **Only the root returns a host provider** (`HostRawElementProvider`). Answering with the window's
  host for every element made each child advertise the window's `WindowPattern` and `TransformPattern`.
- **`GetRuntimeId` is derived from the element's own `node_id`**, so an element keeps its identity
  across frames. (UIA does not appear to call it for these fragments — it derives identity from the
  host — but a client that does gets a stable answer.)
- **Unsupported properties answer with `UiaGetReservedNotSupportedValue`**, not an error: the protocol
  distinguishes "no value" from "not supported", and an error fails the whole property read.
- **A pattern an element does not have answers S_OK with a NULL interface** (`no_pattern`), which is
  what "not implemented" means for `GetPatternProvider` — a client asking the wrong pattern is routine.

Role mapping:

| semantics | UIA control type | pattern |
|---|---|---|
| Button | Button | Invoke |
| Checkbox, Switch | CheckBox | Toggle |
| RadioButton, single-choice SegmentedButton | RadioButton | SelectionItem |
| Tab | TabItem | SelectionItem |
| Image | Image | — |
| ProgressBar | ProgressBar | RangeValue (read-only) when a value is reported |
| Dialog | Pane | — |
| *(no role, but named)* | Text | — |
| the window itself | Window | — |

UIA has no switch control type, so a switch lands on CheckBox — the nearest honest neighbour, since
what it reports (a toggleable state) is what the control type means.

**An element can offer several patterns at once**, and what it offers follows from what it can do: a
click target offers Invoke, a checked control offers Toggle, a selected one offers SelectionItem. A
checkbox is therefore Invoke *and* Toggle — a client may click it or read and change its state, and
`IsInvokePatternAvailable` is true alongside a working Toggle. (An earlier version returned a single
pattern per element, which left an enabled checkbox offering only Invoke while its Toggle state sat
unreachable.)

Two gaps the bridge surfaces in the examples themselves:

- An icon-only control has no text to be named by, so it needs `content_description`. The shared
  example chrome's settings button was announced as the window's own title until it was given one.
- A control whose label is a SIBLING rather than a child reports an empty name: `Column { Text("Row 1");
  Checkbox(..) }` composes a checkbox with nothing inside it, so the element has no name to announce.
  Naming it is `Modifier::semantics(SemanticsConfig::new().content_description("Row 1"))` on the
  control (Compose has the same requirement — a label next to a control is not associated with it
  automatically). The checkboxes in `checkbox_demo` read as `''` for exactly this reason, until the
  demo was rebuilt: every control whose label sits beside it now carries a `content_description`, so
  the current demo is the working demonstration of this rule rather than another instance of the gap.
- A `LoadingIndicator` reads as a progress bar with no value, which is right — but nothing ANNOUNCES
  that it appeared. A live region would, and an indicator is a reasonable candidate: it is the
  component whose appearance is the information. `Snackbar` already does this; the loading family has
  not been given the mode, because a spinner that lingers would be announced on every frame it stays
  mounted and the honest answer needs a decision about when it is "new".

Known limits of this slice:

- Toggle and SelectionItem fire, but they do it the way Invoke does — by queueing a click
  (`UiAction::Invoke`), because a click is winia's one activation path. The element's own handler
  decides the new value, which is why the provider does not compute it. `AddToSelection` /
  `RemoveFromSelection` are refused with `UIA_E_NOTSUPPORTED`: winia's selectable controls are
  single-choice, so "add to the selection" has no meaning and saying so beats faking it.
- A refusal must be an ERROR, not S_OK. Measured: answering `AddToSelection` with the same empty
  `Error` that means "no pattern" made the client see success — the empty `Error` maps to S_OK, which
  is what `GetPatternProvider` needs for "this element does not have that pattern", but a lie for a
  method the provider declines to perform.
- The window's own rectangle and the native frame come from the host provider; the semantics tree
  describes the client area.
- A property change on an element that is NOT focused is not announced. A counter going 3→4, a
  checkbox ticked by code, a progress bar advancing — a client sees those when it re-reads. That is
  deliberate and bounded on purpose; see the notifications section for why announcing them would make
  a screen reader unusable. Content that must be spoken unprompted says so with `live_region`.

## Notifications

A screen reader that has to poll is a screen reader that misses things, so the bridge raises the
events that matter. `notify` runs once per rendered frame, right after the snapshot is published:

| change | event |
|---|---|
| the focused element moved | `UIA_AutomationFocusChangedEventId`, raised from the newly focused element (from the window root when focus left every element) |
| the tree's SHAPE changed | `UIA_StructureChangedEventId` with `ChildrenInvalidated`, from the root — "I do not know which child moved, re-read" |
| a property of the **focused** element changed | `UiaRaiseAutomationPropertyChangedEvent` for `Name`, `IsEnabled`, `ToggleState`, `SelectionItemIsSelected`, `RangeValue.Value` |
| a **live region** appeared or its text changed | `UIA_LiveRegionChangedEventId`, raised from that element |

All four are gated on `UiaClientsAreListening`: with nobody listening the bridge does nothing at all,
and forgets what it last reported so a client attaching later sees the next change as its first
(it reads the current state on attach anyway).

**Property changes are reported for the focused element only, and that bound is the design.** At most
one element has focus, so this can never flood a client. Reporting every element's changes would: a
progress bar advancing is a property change every frame, and a screen reader announcing each one is
unusable — which is why Compose announces a bar's value when it is focused, not as it moves. The old
value is reported as an empty VARIANT ("changed, previous value unknown", UIA's own convention for
this) and the new one is read back from the provider, so the event can never disagree with what a
client would get by asking.

**Live regions are the other case: content that changes without focus arriving at it.**
`SemanticsConfig::live_region(LiveRegionMode::Polite | Assertive)` marks an element, and the mode also
goes out as `UIA_LiveSettingPropertyId` (0 off / 1 polite / 2 assertive). `Snackbar` declares itself
polite, which is what makes it spoken at all.

Getting that declaration in the right place took a measurement: put on the whole snackbar row it
**absorbed the action button** (a claim owns its subtree), so a client could hear "文件已保存 撤销"
and had no element left to invoke Undo on. The mode belongs on the message, which leaves the bar as
`Text '文件已保存' LIVE=polite` next to `Button '撤销' click` — the announcement is exactly the
message and the action stays reachable. `semantics_are_published_per_frame_and_follow_the_state`
asserts both halves, and `tools/uia_live_region_verify.py` + `verify_uia_live_region.ps1` (unversioned)
confirm a real UIA client receives the event.

The shape comparison is [`crate::semantics::WindowSemantics::structure_fingerprint`] — node ids and
child counts, NOT names or states. That distinction is the point: a label changing is a property
change, and reporting it as a structural change would make every counter tick look like a rebuilt
tree. It also pins an invariant the bridge depends on: **node ids are stable across frames**, which is
what lets a provider be cached per element and what the fingerprint's stability rests on (both
asserted in `semantics::tests`).

Verified end to end with `tools/uia_focus_verify.py` + `tools/verify_uia_focus.ps1` (unversioned): a
real UIA client in C# registers both handlers, the driver presses Tab three times and opens a dialog,
and the counts match the app's own — 4 focus changes and 1 structural change, with the last focus
event naming `ControlType.Button 'One action'`. Two traps are encoded in that probe because both cost
a debugging round:

- A PowerShell scriptblock cannot be the handler: UIA invokes it on a COM callback thread, where it
  fails silently (measured: the app raised three events, all `S_OK`, and the handler counted zero).
  The probe compiles a C# class with `Add-Type`.
- Registering on the desktop root counts every application: the first run's "focus change" was
  `ControlType.ListItem 'Escrcpy'` — another editor on the same machine. The handler filters by
  process id and scopes the structure subscription to the window under test.
