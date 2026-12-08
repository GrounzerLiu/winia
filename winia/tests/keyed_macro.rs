//! keyed_stmt! + composable_keyed macro smoke tests — expansion/run must not panic.
//!
//! ⚠ Final contract (key-system-design.md §9: the compile-time substitution mechanism was cut):
//! `#[composable_keyed]` only injects an RAII scope guard, and does **not** perform remember/next_key
//! compile-time substitution — bare ctx calls must be marked with `keyed_stmt!` to get a statement-stable base,
//! otherwise it fail-fast panics at runtime (see the negative test below).
use winia::prelude::*;
use winia::runtime::composer::Composer;

#[composable_keyed]
fn light_ui(ctx: &mut ComposeCtx, flag: bool) {
    // Final contract: remember also needs the keyed_stmt! marker (statement id = hash of the call site)
    let count = keyed_stmt!({ ctx.remember(|| 0) });
    if flag {
        keyed_stmt!({
            Text::new("x").build(ctx);
        });
    }
    let _ = count.get();
}

#[test]
fn composable_keyed_runs() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    for _ in 0..2 {
        composer.compose(|ctx| {
            light_ui(ctx, true);
        });
    }
    composer.layout(winia::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let root = composer.layout_root_idx().unwrap();
    // The Text inside keyed_stmt is materialized and measured (size is non-zero after layout)
    let n = &composer.arena_nodes()[root];
    assert!(
        n.measured_size.width > 0.0 && n.measured_size.height > 0.0,
        "keyed_stmt 内组件应物化并测量（size={:?}）",
        n.measured_size
    );
}

#[composable_keyed]
fn keyed_returns(ctx: &mut ComposeCtx) -> i32 {
    let v = keyed_stmt!({ ctx.remember(|| 42) });
    v.get()
}

/// Final fail-fast contract: a bare remember inside composable_keyed (without keyed_stmt!/ctx.key)
/// must panic — silent degradation would reintroduce cross-statement key drift (root cause per design doc §1.2).
#[test]
fn composable_keyed_bare_remember_fails_fast() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    #[composable_keyed]
    fn bare(ctx: &mut ComposeCtx) {
        let _ = ctx.remember(|| 0);
    }
    let result = catch_unwind(AssertUnwindSafe(move || {
        let mut composer = Composer::new();
        composer.compose(bare);
    }));
    assert!(result.is_err(), "裸 remember 应 fail-fast panic");
}

#[test]
fn composable_keyed_supports_return() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let mut out = 0;
    composer.compose(|ctx| {
        out = keyed_returns(ctx);
    });
    assert_eq!(out, 42, "composable_keyed 支持返回值");
}
