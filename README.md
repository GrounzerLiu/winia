# Winia v2

基于 **winit + skia-safe** 的声明式跨平台 GUI 框架，架构对标 Jetpack Compose，纯 Rust 实现。

Declarative composition (`#[composable]` functions and content closures), chained modifiers, incremental recomposition, and an in-house layout/animation engine. Rendering uses Skia Graphite on wgpu, with no external UI framework dependency.

> 默认分支：`v2`（合并主线）。项目仍在演进中，但核心功能已可用且有测试保障。

## 快速开始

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

## 功能

- **组件**：Text / RichText / TextField / Button / FloatingActionButton / TopAppBar / Scaffold / ListItem / LazyColumn / Column / Row / Stack / SelectionContainer / Window（多窗口）/ Popup / Dialog / DropdownMenu / AnimatedVisibility / AnimatedContent / AnimatedSize / Crossfade
- **Modifier**：布局（size / padding / offset / align / aspectRatio / requiredSize / 权重 / 滚动）、绘制（background / border / clip / shadow / blur / backdropBlur）、图形层（alpha / scale / rotate / rotationX/Y / cameraDistance / shadowElevation / transformOrigin / clip）、交互（clickable / focusable / hoverable / tap / double-tap / long-press / drag / key / pointer）、水波纹 `ripple`
- **交互源**：`MutableInteractionSource` + `ComponentState`（press / focus / hover / drag），Button 状态取色与阴影
- **动画**：Tween / Spring / Keyframes / Repeatable / Decay + `animate_*AsState` 族 + AnimatedVisibility / AnimatedContent / AnimatedSize / Crossfade
- **Rendering**: Skia Graphite/wgpu, GraphicsLayer 2D/3D transforms, HiDPI, and backdrop blur (immediate snapshots aligned with Compose semantics).
- **调试**：`debug-server` 特性——WebSocket 调试通道（模拟点击/滚动/截图/读布局树）
- **渲染**：`Brush` 渐变填充（线性 / 径向 / 扫描 + stops / tile 模式，`Modifier::background_brush`；见 `docs/brush.md`）
- **无障碍**：`semantics` 语义树（role / name / state，`Modifier::semantics`）+ `accessibility` 特性——Windows UI Automation 桥，屏幕阅读器可读取并操作界面（默认关闭；见 `docs/semantics.md`）

## 运行与测试

```bash
cargo run -p winia --example counter          # 计数器 + 滚动 + 多窗口示例
cargo test -p winia --lib                     # 730 个单元/布局/渲染测试
cargo test --test ui_test --features debug-server  # UI 集成测试（真实窗口）
```

The Graphite/wgpu Skia variant builds from source and needs a C++ toolchain plus LLVM/Clang. See
[rendering-backends.md](docs/rendering-backends.md) for Windows path and `CARGO_HOME` requirements.

更多示例见 `winia/examples/`（动画、组件、手势、GraphicsLayer、交互、Overlay、TextField、选区、文本与富文本等 13 个）。

## 文档

- [Button 组件文档](docs/button.md) — Button API、实现细节与未实现项
- [Icon 组件文档](docs/icon.md) — Icon API、实现细节、可变字体轴与未实现项
- [Floating Action Button 文档](docs/floating-action-button.md) — M3 图标型 FAB、尺寸、颜色与交互
- [ListItem 文档](docs/list-item.md) — M3 一行/二行/三行列表项、slots 与 LazyColumn 集成
- [Typography 文档](docs/typography.md) — M3 字体 token、继承优先级与兼容策略
- [滚动子系统 review 清单](docs/scroll-review.md) — 状态/修饰符/滚轮/嵌套/fling/回弹/滚动条逐项核对，缺陷与缺失 API 已修，附实测数字
- [Text 子系统 review 清单](docs/text-review.md) — 对 Compose 逐项核对的缺陷/差异/缺失 API，含实测数字与未修原因
- [TextField review 清单](docs/text-field-review.md) — bugs, Compose gaps and authoring-guide conformance found by the 2026-12-03 review
- [Selection 子系统 review 清单](docs/selection-review.md) — SelectionContainer 与其拖动管线对照 Compose，含实测数字与未修原因
- [视觉回归矩阵](docs/visual-regression.md) — light/dark、LTR/RTL、自定义 Typography 与组件语义快照
- [TopAppBar 文档](docs/top-app-bar.md) — 四种高度变体、Typography 与共享滚动 offset 折叠
- [Scaffold 文档](docs/scaffold.md) — top/bottom/content/FAB 页面布局与 RTL 定位
- [Nested Scroll 文档](docs/nested-scroll.md) — pre/post scroll、TopAppBarState 与行为工厂
- [滚动布局研究](docs/scroll-study.md) — 分层、协议、一次滚轮/一次拖拽的完整链路，以及与 Compose 的差距清单
- [Animation review](docs/animation-review.md) — against animation-core 1.13.0-beta01: fixed / open / missing
- [Debug Server 指南](docs/debug-server.md) — WS/stdin 调试通道：事件注入、布局树（含 overlay）、帧抓取
- [架构文档](docs/architecture.md) — 当前的模块分层、一帧的流程、各子系统与 Compose 对照
- [Compose gap audit](docs/compose-gap-audit.md) — non-component runtime, UI-core, navigation, and platform gaps (v2 @ 64155b0)
- [Permission design](docs/permissions-design.md) — capability model, platform backends, special permissions, and request flow
- [Back navigation design](docs/back-navigation.md) — Android back gesture and predictive back: dispatcher, JNI bridge, NavDisplay preview pop, overlay unification
- [Windowing design](docs/windowing-design.md) — window identity, lifetime and state: four invariants, one authority per attribute, close pipeline, command queue
- [组件编写契约](docs/component-authoring.md) — 新增组件的 MUST/SHOULD 规则，每条附上它防住的那种失败
- [v2 设计稿](docs/v2-design-notes.md) — v1→v2 那轮的设计意图与决策记录（历史，路径已过时）
- [UI 测试框架](docs/ui-testing.md) — 集成测试的用法与坑

## Workspace

| Crate | Purpose |
|-------|---------|
| `winia` | UI framework core: composition, layout, rendering, animation and components |
| `winia-macros` | Procedural macros: `#[composable]`, `#[app_root]`, `run_app!` |
| `material-shapes` | Material 3 shape geometry used by `MaterialShapes` |
| `winia-material-symbols-*` | Optional embedded Material Symbols icon fonts |

## 开发状态

- [x] 组合引擎：增量重组（Skip）、两段式依赖注册、稳定的 key 机制
- [x] 布局：三阶段测量 + 常量折叠 + RTL + 滚动
- [x] 渲染：Modifier 链 + GraphicsLayer（2D/3D/阴影）+ 背景模糊
- [x] 组件与交互：见上方功能清单（含 InteractionSource 与水波纹）
- [x] 动画系统：值/颜色/尺寸动画 + 容器动画
- [ ] 远期：LazyColumn、TextField label/内置容器视觉、其余 Compose 对齐项

## 许可证

Apache-2.0
