//! Attribute macros of the `winia` composition system.
//!
//! ## `#[composable]`
//!
//! Marks a "composable function" (whose first parameter must be `ctx: &mut ComposeCtx`) as a **function-level composition scope**:
//! Injects `ctx.start_scope()` automatically at the start of the function body and `ctx.end_scope()` at the end.
//! `State::get()` expressions inside the function body (outside components) register with this function scope —
//! a dependent State change → scope invalidated → **the whole function re-runs** (modeled after Compose @Composable).
//!
//! ```rust,ignore
//! // Example snippet: the winia-macros crate cannot depend on winia (circular dependency) — only shows the API shape
//! use winia::ComposeCtx;
//! use winia::core::state::State;
//!
//! #[composable]
//! fn section2(ctx: &mut ComposeCtx, alpha: &State<f32>) {
//!     // Write expressions directly — they register with this function scope; alpha changes → this function re-runs
//!     let w = alpha.get() * 200.0 + 50.0;
//!     Column::new().modifier(Modifier::new().size(w, 30.0)).build(ctx, |ctx| { /* ... */ });
//! }
//! ```
//!
//! Limitations (v1):
//! - The function must have a parameter named `ctx` whose type contains `ComposeCtx` (in any position)
//! - **Early `return` is not supported** (end_scope would not run automatically before a return; use a trailing expression)
//! - `async fn` / generics / `where` clauses are not supported (simplified in v1)

use proc_macro::TokenStream;
use quote::quote;
use syn::{ItemFn, Stmt, parse_macro_input};

/// FNV-1a string hash (function name → scope source hash; the key base of statement ids)
fn fnv64(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Whether a statement contains ctx composition calls (the smart-injection test — decides whether enter_stmt is injected):
/// recursively checks the expression tree — method receivers that are ctx_ident (ctx.remember/ctx.next_key/
/// ctx.animate_*), call arguments containing ctx (foo(ctx), build(ctx, ...)), and content closures
/// (parameter name == ctx_ident). Pure computation statements (without ctx) are not injected — zero guards, zero expansion.
fn stmt_uses_ctx(stmt: &Stmt, ctx: &syn::Ident) -> bool {
    match stmt {
        Stmt::Local(l) => l
            .init
            .as_ref()
            .map(|i| expr_uses_ctx(&i.expr, ctx))
            .unwrap_or(false),
        Stmt::Expr(e, _) => expr_uses_ctx(e, ctx),
        _ => false,
    }
}

fn expr_uses_ctx(expr: &syn::Expr, ctx: &syn::Ident) -> bool {
    match expr {
        syn::Expr::MethodCall(m) => {
            let recv_is_ctx = matches!(&*m.receiver, syn::Expr::Path(p) if p.path.is_ident(ctx));
            if recv_is_ctx {
                return true;
            }
            if expr_uses_ctx(&m.receiver, ctx) {
                return true;
            }
            m.args.iter().any(|a| expr_uses_ctx(a, ctx))
        }
        syn::Expr::Call(c) => {
            if expr_uses_ctx(&c.func, ctx) {
                return true;
            }
            c.args.iter().any(|a| expr_uses_ctx(a, ctx))
        }
        syn::Expr::Closure(cl) => {
            // content closures (parameter name == ctx_ident) → their body is handled separately at statement-level injection time —
            // here we only mark "contains ctx" (its body is covered by the recursive injection right after)
            if cl.inputs.iter().any(|p| closure_pat_is_ctx(p, ctx)) {
                return true;
            }
            expr_uses_ctx(&cl.body, ctx)
        }
        syn::Expr::If(e) => {
            expr_uses_ctx(&e.cond, ctx)
                || e.then_branch.stmts.iter().any(|s| stmt_uses_ctx(s, ctx))
                || e.else_branch
                    .as_ref()
                    .map(|(_, b)| expr_uses_ctx(b, ctx))
                    .unwrap_or(false)
        }
        syn::Expr::Block(b) => b.block.stmts.iter().any(|s| stmt_uses_ctx(s, ctx)),
        syn::Expr::Match(m) => {
            expr_uses_ctx(&m.expr, ctx)
                || m.arms.iter().any(|arm| match &*arm.body {
                    syn::Expr::Block(b) => b.block.stmts.iter().any(|s| stmt_uses_ctx(s, ctx)),
                    body => expr_uses_ctx(body, ctx),
                })
        }
        syn::Expr::ForLoop(f) => {
            expr_uses_ctx(&f.expr, ctx) || f.body.stmts.iter().any(|s| stmt_uses_ctx(s, ctx))
        }
        syn::Expr::While(w) => {
            expr_uses_ctx(&w.cond, ctx) || w.body.stmts.iter().any(|s| stmt_uses_ctx(s, ctx))
        }
        syn::Expr::Paren(p) => expr_uses_ctx(&p.expr, ctx),
        syn::Expr::Reference(r) => expr_uses_ctx(&r.expr, ctx),
        syn::Expr::Unary(u) => expr_uses_ctx(&u.expr, ctx),
        syn::Expr::Path(p) => p.path.is_ident(ctx),
        syn::Expr::Tuple(t) => t.elems.iter().any(|e| expr_uses_ctx(e, ctx)),
        _ => false,
    }
}

fn closure_pat_is_ctx(pat: &syn::Pat, ctx: &syn::Ident) -> bool {
    match pat {
        syn::Pat::Ident(pi) => pi.ident == *ctx,
        syn::Pat::Type(pt) => matches!(&*pt.pat, syn::Pat::Ident(pi) if pi.ident == *ctx),
        _ => false,
    }
}

/// Parses the attribute arguments of `#[composable]` / `#[composable(ident)]`: empty → default `ctx`;
/// non-empty → must be a single identifier (the composition parameter name). Panics on parse failure (compile-time error).
/// Takes proc_macro2 (converted once at the macro entry; unit tests can test it directly).
fn parse_ctx_ident(attr: proc_macro2::TokenStream) -> syn::Ident {
    if attr.is_empty() {
        syn::Ident::new("ctx", proc_macro2::Span::call_site())
    } else {
        syn::parse2::<syn::Ident>(attr)
            .expect("#[composable(ident)] 属性参数必须是单个标识符（如 #[composable(c)]）")
    }
}

/// Statement id injection: every statement is wrapped in `ctx.enter_stmt(id)` (an RAII guard) —
/// the id is a sequence number fixed at compile time by the source structure (does not drift on structure change — modeled after Compose call-site keys).
/// Recurses into control-flow bodies (the statement blocks of if/for/while/block/match) to keep injecting; closure bodies are skipped
/// (content runs at an unpredictable time and is managed by the outer call site).
/// ⚠ Smart injection: only statements containing ctx composition calls are injected (stmt_uses_ctx) — pure computation statements
/// get zero guards and zero expansion (expansion size scales with the number of actual composition calls, not the statement count).
///
/// Statement ids are the compile-time key components of remember/next_key (key_for(fn_hash, id, sequence)) —
/// at runtime `remember_at(KEY)` mixes the call chain + iteration seq; structure changes/scrolling do not drift.
fn inject_stmt_ids(stmts: Vec<Stmt>, ctx: &syn::Ident, counter: &mut u32) -> Vec<Stmt> {
    let mut out = Vec::new();
    let last = stmts.len().saturating_sub(1);
    for (index, stmt) in stmts.into_iter().enumerate() {
        let id = *counter;
        *counter += 1;
        // Only the FINAL statement of a block is a tail expression, and only it has to be left
        // unwrapped. This used to be decided by shape (`Stmt::Expr(_, None)`, i.e. "no semicolon"),
        // which also matches a mid-body `if` / `for` / `while` / `match` — those are legitimately
        // written without a semicolon, so they were treated as tails and silently lost their guard
        // (measured: `if a > 0 { … }` in the middle of a body emitted with no wrapping block).
        let is_tail = index == last;
        // Inject recursively first (if/while/for/match conditions and bodies, closure bodies, let inits, and content closures nested
        // in expressions) — then decide the wrapping by statement shape (tail expression unwrapped / let init wrapped in a guard
        // block / others wrapped in a guard block). ⚠ This injection point must run for every statement — missing it makes
        // nested closure-body keys degrade to path hashing (structure-change drift would recur)
        let stmt = inject_nested(stmt, ctx, counter);
        // Smart injection: a statement without ctx composition calls goes back unchanged (no injection)
        if !stmt_uses_ctx(&stmt, ctx) {
            out.push(stmt);
            continue;
        }
        match stmt {
            // Tail expressions are not wrapped in push/pop — wrapping would swallow the tail value
            // (`{ 300.0 }` becoming `{ push; 300.0; pop }` → the block value turns into (), breaking if/block expression typing).
            // Tail expressions are usually value expressions (composable functions return (), no build) — recursion still injects inner blocks.
            // The `None` arm is the "no semicolon" case; combined with `is_tail` it means
            // "the block's final expression", which is the only shape that must stay bare.
            Stmt::Expr(e, None) if is_tail => {
                out.push(Stmt::Expr(e, None));
            }
            // let: the init is wrapped in a guard block (`let x = { guard; <init> };`) — when an early return/panic inside the init expression
            // leaves the block, the guard drop pops automatically (explicit push/pop would leak);
            // the block wrapper does not break variable scoping (the let stays outside the block; value = the init block's value)
            Stmt::Local(mut l) => {
                if let Some(init) = l.init.take() {
                    let pat = l.pat;
                    let init_expr = *init.expr;
                    let diverge = init.diverge.map(|(else_tok, else_expr)| {
                        (
                            else_tok,
                            Box::new(inject_expr_blocks(*else_expr, ctx, counter)),
                        )
                    });
                    let mut new_l = syn::Local {
                        attrs: l.attrs,
                        let_token: l.let_token,
                        modifiers: l.modifiers,
                        pat,
                        init: None,
                        semi_token: l.semi_token,
                    };
                    new_l.init = Some(syn::LocalInit {
                        eq_token: init.eq_token,
                        expr: Box::new(
                            syn::parse_quote!({ let __stmt_guard = #ctx.enter_stmt(#id); #init_expr }),
                        ),
                        diverge,
                    });
                    out.push(Stmt::Local(new_l));
                } else {
                    // No init (`let x;`) — no build — no injection
                    out.push(Stmt::Local(l));
                }
            }
            // Other statements: wrapped in an RAII guard block — when the statement block exits (including return/break/continue/
            // panic early exits), the guard drop pops_stmt automatically (an explicit pop would leak the stmt
            // stack on early exit → later statement keys silently misalign)
            stmt => {
                out.push(syn::parse_quote!({
                    let __stmt_guard = #ctx.enter_stmt(#id);
                    #stmt
                }));
            }
        }
    }
    out
}

/// Recursively injects into nested statement blocks (control-flow bodies), rebuilding the AST
fn inject_nested(stmt: Stmt, ctx: &syn::Ident, counter: &mut u32) -> Stmt {
    match stmt {
        Stmt::Expr(expr, semi) => {
            let e = inject_expr_blocks(expr, ctx, counter);
            Stmt::Expr(e, semi)
        }
        // The let init expression is injected recursively too (the build inside a branch of `let x = if a { build } else {...}`
        // gets a statement-level key — consistent with the "statement-level keys do not drift" promise)
        Stmt::Local(mut l) => {
            if let Some(init) = l.init.take() {
                let injected = inject_expr_blocks(*init.expr, ctx, counter);
                l.init = Some(syn::LocalInit {
                    eq_token: init.eq_token,
                    expr: Box::new(injected),
                    diverge: init.diverge,
                });
            }
            Stmt::Local(l)
        }
        other => other, // items are not descended into (nested closures/blocks are covered by statement-level push)
    }
}

fn inject_block(block: syn::Block, ctx: &syn::Ident, counter: &mut u32) -> syn::Block {
    let stmts = inject_stmt_ids(block.stmts, ctx, counter);
    syn::Block {
        brace_token: block.brace_token,
        stmts,
    }
}

fn inject_expr_blocks(expr: syn::Expr, ctx: &syn::Ident, counter: &mut u32) -> syn::Expr {
    match expr {
        syn::Expr::If(mut e) => {
            e.cond = Box::new(inject_expr_blocks(*e.cond, ctx, counter));
            e.then_branch = inject_block(e.then_branch, ctx, counter);
            if let Some((_, else_expr)) = e.else_branch.take() {
                let else_expr = inject_expr_blocks(*else_expr, ctx, counter);
                e.else_branch = Some((syn::token::Else::default(), Box::new(else_expr)));
            }
            syn::Expr::If(e)
        }
        syn::Expr::ForLoop(mut e) => {
            e.expr = Box::new(inject_expr_blocks(*e.expr, ctx, counter)); // iterable
            e.body = inject_block(e.body, ctx, counter);
            syn::Expr::ForLoop(e)
        }
        syn::Expr::While(mut e) => {
            e.cond = Box::new(inject_expr_blocks(*e.cond, ctx, counter));
            e.body = inject_block(e.body, ctx, counter);
            syn::Expr::While(e)
        }
        syn::Expr::Block(mut e) => {
            e.block = inject_block(e.block, ctx, counter);
            syn::Expr::Block(e)
        }
        syn::Expr::Match(mut e) => {
            e.expr = Box::new(inject_expr_blocks(*e.expr, ctx, counter)); // scrutinee
            for arm in e.arms.iter_mut() {
                // syn 3 folds match guards into the pattern as Pat::Guard(PatGuard)
                if let syn::Pat::Guard(guard) = &mut arm.pat {
                    let g = std::mem::replace(&mut guard.guard, Box::new(syn::parse_quote!(true)));
                    guard.guard = Box::new(inject_expr_blocks(*g, ctx, counter));
                }
                let body = std::mem::replace(&mut arm.body, Box::new(syn::parse_quote!(())));
                if let syn::Expr::Block(b) = *body {
                    let injected = inject_block(b.block, ctx, counter);
                    *arm.body = syn::Expr::Block(syn::ExprBlock {
                        attrs: b.attrs,
                        label: b.label,
                        block: injected,
                    });
                } else {
                    // Non-Block arm bodies (expression arms) are recursed into as well
                    *arm.body = inject_expr_blocks(*body, ctx, counter);
                }
            }
            syn::Expr::Match(e)
        }
        // Function calls: traverse both func + arguments (content closures usually sit in a build(...) argument position)
        syn::Expr::Call(mut e) => {
            let f = std::mem::replace(&mut *e.func, syn::parse_quote!(0));
            *e.func = inject_expr_blocks(f, ctx, counter);
            for arg in e.args.iter_mut() {
                let a = std::mem::replace(arg, syn::parse_quote!(0));
                *arg = inject_expr_blocks(a, ctx, counter);
            }
            syn::Expr::Call(e)
        }
        // Method calls (build(ctx, |ctx| {...})): traverse both receiver + arguments (fixes missing injection for chained receivers)
        syn::Expr::MethodCall(mut e) => {
            let recv = std::mem::replace(&mut *e.receiver, syn::parse_quote!(0));
            *e.receiver = inject_expr_blocks(recv, ctx, counter);
            for arg in e.args.iter_mut() {
                let a = std::mem::replace(arg, syn::parse_quote!(0));
                *arg = inject_expr_blocks(a, ctx, counter);
            }
            syn::Expr::MethodCall(e)
        }
        // Closures: **first parameter** == ctx_ident → content closure (by convention); inject its body.
        // Extra parameters are allowed: the framework already provides two-parameter content APIs (`BoxWithConstraints::build(ctx, |ctx, scope| ..)`,
        // `TabRow::indicator(|ctx, scope| ..)`), while the old "exactly one parameter" test left these closure bodies **without**
        // injected statement keys — putting a component inside would panic in next_key ("no stable key source").
        // Verified: the tab-indicator demo panicked outright before this was relaxed.
        syn::Expr::Closure(mut e) => {
            let is_content = match e.inputs.first() {
                Some(syn::Pat::Ident(pi)) if pi.ident == *ctx => true,
                // The type-annotated form `|ctx: &mut ComposeCtx|` (the inner pattern of Pat::Type is a Pat::Ident)
                Some(syn::Pat::Type(pt)) => {
                    matches!(&*pt.pat, syn::Pat::Ident(pi) if pi.ident == *ctx)
                }
                _ => false,
            };
            if is_content {
                // async closures excluded (deferred execution — the injected guard would run at the wrong time)
                if !e.asyncness.is_some() {
                    let body = std::mem::replace(&mut e.body, Box::new(syn::parse_quote!(())));
                    let injected = inject_expr_blocks(*body, ctx, counter);
                    e.body = Box::new(injected);
                }
            }
            syn::Expr::Closure(e)
        }
        // Paren/reference/deref/unary: recurse into the subexpression
        syn::Expr::Paren(mut e) => {
            *e.expr = inject_expr_blocks(*e.expr, ctx, counter);
            syn::Expr::Paren(e)
        }
        syn::Expr::Reference(mut e) => {
            *e.expr = inject_expr_blocks(*e.expr, ctx, counter);
            syn::Expr::Reference(e)
        }
        syn::Expr::Unary(mut e) => {
            *e.expr = inject_expr_blocks(*e.expr, ctx, counter);
            syn::Expr::Unary(e)
        }
        // Binary/assign: recurse into both sides
        syn::Expr::Binary(mut e) => {
            *e.left = inject_expr_blocks(*e.left, ctx, counter);
            *e.right = inject_expr_blocks(*e.right, ctx, counter);
            syn::Expr::Binary(e)
        }
        syn::Expr::Assign(mut e) => {
            *e.left = inject_expr_blocks(*e.left, ctx, counter);
            *e.right = inject_expr_blocks(*e.right, ctx, counter);
            syn::Expr::Assign(e)
        }
        // Collection literals: recurse into elements/fields
        syn::Expr::Array(mut e) => {
            for el in e.elems.iter_mut() {
                let a = std::mem::replace(el, syn::parse_quote!(0));
                *el = inject_expr_blocks(a, ctx, counter);
            }
            syn::Expr::Array(e)
        }
        syn::Expr::Tuple(mut e) => {
            for el in e.elems.iter_mut() {
                let a = std::mem::replace(el, syn::parse_quote!(0));
                *el = inject_expr_blocks(a, ctx, counter);
            }
            syn::Expr::Tuple(e)
        }
        syn::Expr::Repeat(mut e) => {
            *e.expr = inject_expr_blocks(*e.expr, ctx, counter);
            *e.len = inject_expr_blocks(*e.len, ctx, counter);
            syn::Expr::Repeat(e)
        }
        syn::Expr::Struct(mut e) => {
            for f in e.fields.iter_mut() {
                let fe = std::mem::replace(&mut f.expr, syn::parse_quote!(0));
                f.expr = inject_expr_blocks(fe, ctx, counter);
            }
            syn::Expr::Struct(e)
        }
        // Index/field access: recurse into the base
        syn::Expr::Index(mut e) => {
            *e.expr = inject_expr_blocks(*e.expr, ctx, counter);
            *e.index = inject_expr_blocks(*e.index, ctx, counter);
            syn::Expr::Index(e)
        }
        syn::Expr::Field(mut e) => {
            *e.base = inject_expr_blocks(*e.base, ctx, counter);
            syn::Expr::Field(e)
        }
        // Loop/block variants: inject the body
        syn::Expr::Loop(mut e) => {
            e.body = inject_block(e.body, ctx, counter);
            syn::Expr::Loop(e)
        }
        // async blocks excluded (deferred resumption — the event loop keeps running across awaits, and the guard would hang on
        // the thread_local stack and cross-talk with other windows' compositions; consistent with the async closure exclusion)
        syn::Expr::Async(e) => syn::Expr::Async(e),
        syn::Expr::Unsafe(mut e) => {
            e.block = inject_block(e.block, ctx, counter);
            syn::Expr::Unsafe(e)
        }
        syn::Expr::TryBlock(mut e) => {
            e.block = inject_block(e.block, ctx, counter);
            syn::Expr::TryBlock(e)
        }
        _ => expr, // literals/paths/macro calls etc. have no (visible) children (macro contents are not injected — accepted)
    }
}

/// Transforms the function into a composition scope: `ctx.start_scope_keyed(source hash)` at the start (stable function-level key),
/// each statement wrapped in push_stmt/pop_stmt (stable statement-level key), and `ctx.end_scope()` at the end.
/// scope key = call-chain hash (multi-instance isolation — the same method's 16 fields and list multi-instances are all
/// distinguished by the call-site chain); when the call chain is empty (tests/composition top level), fall back to the signature hash.
#[proc_macro_attribute]
pub fn composable(attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);
    let ItemFn {
        attrs,
        vis,
        modifiers,
        sig,
        block,
    } = input;

    // Validate: the function must have a parameter named ctx_ident (#[composable(c)] specifies c, default ctx;
    // its identifier is captured for the injected calls)
    let attr_ident = parse_ctx_ident(attr.into());
    let ctx_ident = sig
        .inputs
        .iter()
        .find_map(|arg| match arg {
            syn::FnArg::Typed(pat_type) => match &*pat_type.pat {
                syn::Pat::Ident(pat_ident) if pat_ident.ident == attr_ident => {
                    Some(pat_ident.ident.clone())
                }
                _ => None,
            },
            _ => None,
        })
        .unwrap_or_else(|| {
            panic!(
                "#[composable({})] 函数必须有一个名为 `{}` 的参数（如 `{}: &mut ComposeCtx`）",
                attr_ident, attr_ident, attr_ident
            )
        });

    // Extract the function body statements (the RAII scope guard supports return values — the function body stays as-is,
    // the tail expression returns naturally; the guard is declared at the start and dropped last when the function returns)
    let mut stmts: Vec<Stmt> = block.stmts.clone();
    let tail = stmts.pop();

    // Function-level source hash: signature tokens + definition location (line:column) — methods with identical signatures
    // (different structs share identical build signature tokens) are distinguished by source location — fnv64(sig@loc)
    // is unique; proc_macro::Span's call_site points at the attribute location (the function definition site)
    let sig_str = quote!(#sig).to_string();
    let span = proc_macro::Span::call_site();
    let loc = format!("{}:{}", span.line(), span.column());
    let fn_hash = fnv64(&format!("{sig_str}@{loc}"));
    // Inject the RAII scope guard at the start (Drop runs end_scope automatically — supports return values/early return;
    // scope key = call-chain hash (multi-instance isolation); when the chain is empty, fall back to the signature@location hash)
    let start = quote! { let __composable_scope = #ctx_ident.start_scope_callchain(#fn_hash); };

    let mut body_stmts = stmts;
    if let Some(o) = tail {
        body_stmts.push(o); // tail expression/let/item put back unchanged — the return value is preserved naturally
    }
    // Statement id injection (push_stmt/pop_stmt for every statement — stable statement-level keys;
    // smart injection: only statements containing ctx composition calls are injected; remember/next_key replaced at compile time)
    let mut stmt_counter: u32 = 0;
    let injected = inject_stmt_ids(body_stmts, &ctx_ident, &mut stmt_counter);

    let mut new_stmts = vec![syn::parse2::<Stmt>(start).unwrap()];
    new_stmts.extend(injected);
    // end_scope is no longer injected — it runs automatically when the __composable_scope guard drops

    let new_block = syn::Block {
        brace_token: block.brace_token,
        stmts: new_stmts,
    };

    // Rebuild the item and let its ToTokens emit it — syn 3's FnModifiers does not implement
    // ToTokens on its own, so a hand-written quote would drop the new modifier slots.
    let new_item = syn::ItemFn {
        attrs,
        vis,
        modifiers,
        sig,
        block: Box::new(new_block),
    };
    TokenStream::from(quote!(#new_item))
}

/// Root composition entry macro (the closure-based #[composable] — preserves outer captures).
///
/// Usage: `winia::app_root!(|ctx| { ... })` yields a root closure with statement-level keys injected,
/// to be passed to `app::run_app`. For everyday use, prefer `winia::run_app!` (the combined entry).
///
/// Expansion: the closure body gets `start_scope_keyed(fixed root hash)` + a per-statement `enter_stmt`
/// (stable statement-level keys — no drift on structure change) + `end_scope()` — every component
/// call site inside the root closure gets the same stable keys as #[composable].
///
/// Difference from #[composable]: it applies to a closure (which can capture main's locals, e.g. a tokio runtime),
/// and there is only one root entry (the scope key is a fixed constant — no source hash needed).
#[proc_macro]
pub fn app_root(input: TokenStream) -> TokenStream {
    TokenStream::from(transform_root_closure(input))
}

/// Application entry macro (combined form): `winia::run_app!(|ctx| { ... })` —
/// equivalent to `app::run_app(winia::app_root!(|ctx| { ... }))`; the root closure automatically gets
/// stable statement-level keys (no drift on structure change).
#[proc_macro]
pub fn run_app(input: TokenStream) -> TokenStream {
    let closure = transform_root_closure(input);
    // Expand into run_app(injected closure) — use the absolute path (at the expansion site the crate name is winia)
    TokenStream::from(quote!(::winia::app::run_app(#closure)))
}

/// Top-level closure macro for tests/nested scenes: `let scene = compose!(|ctx| { ... })` —
/// same injections as app_root! (scope + statement-level keys), but the scope hash uses the **call location**
/// (line:column hash) — multiple scenes within one test / across tests do not collide. Returns the injected
/// closure expression (which can be passed to `composer.compose(scene)`). Component build call sites live inside the closure
/// statements → multi-instances (lists / multiple components in one scene) are isolated by the call chain.
#[proc_macro]
pub fn compose(input: TokenStream) -> TokenStream {
    let span = proc_macro::Span::call_site();
    let loc = format!("{}:{}", span.line(), span.column());
    let root_hash = fnv64(&loc);
    TokenStream::from(transform_root_closure_with_hash(input, root_hash))
}

/// Single-statement key marker (used under the `#[composable_keyed]` lightweight mode):
/// expands to `{ let __stmt_guard = ctx.enter_stmt(location hash); <statement> }` —
/// the statement id derives from the **call location** (line:column hash) — globally unique (fixed at compile time),
/// with no macro-scanned sequence numbers. The outer `ctx` can be used directly inside the statement block.
///
/// When the composition parameter is not `ctx` (`#[composable_keyed(c)]`), specify it with a prefix:
/// `keyed_stmt!(c; { ... })`; the plain block form defaults to `ctx`.
///
/// ```rust,ignore
/// #[composable_keyed]
/// fn light_ui(ctx: &mut ComposeCtx) {
///     keyed_stmt!({ Text::new("x").build(ctx); });   // injects enter_stmt
/// }
/// ```
#[proc_macro]
pub fn keyed_stmt(input: TokenStream) -> TokenStream {
    // proc_macro::Span (not proc_macro2) stably provides line()/column() —
    // the call location is globally unique (file+line+column guaranteed by the compiler)
    let span = proc_macro::Span::call_site();
    let loc = format!("{}:{}", span.line(), span.column());
    let id = fnv64(&loc) as u32;
    // `keyed_stmt!(ident; { ... })`: explicit composition parameter identifier (paired with
    // #[composable_keyed(c)]); the plain block form defaults to `ctx` (a block starts with `{` —
    // unambiguous against the ident prefix)
    let parsed = syn::parse::<KeyedStmtInput>(input)
        .expect("keyed_stmt! 需要一个语句块（keyed_stmt!({ ... })）或显式 ctx 前缀（keyed_stmt!(c; { ... })）");
    let KeyedStmtInput { ctx_ident, block } = parsed;
    // Statements inside the block are injected recursively: the attribute macro cannot see function-like macro contents — keyed_stmt!
    // itself performs statement id injection + remember/next_key compile-time replacement on the block contents when expanding
    // (inject_stmt_ids — including content closure recursion). Statement ids are numbered from **call-site location hash + 1**
    // (the counter's initial value): ① statement ids inside different keyed_stmt call sites do not shift;
    // ② they do not collide with keyed_stmt's own enter_stmt(id) (same-id double nesting would still work
    // — base takes the stack top — but the STMT_SEQ counters are shared, adding a semantically messy layer across frames).
    // keyed_stmt's own enter_stmt(id) sits at the outer layer; the block's statements push on top of it — the chain stays complete.
    let scope_hash = fnv64(&loc);
    let mut counter = (scope_hash as u32).wrapping_add(1);
    let stmts = inject_stmt_ids(block.stmts, &ctx_ident, &mut counter);
    TokenStream::from(quote!({
        let __stmt_guard = #ctx_ident.enter_stmt(#id);
        #(#stmts)*
    }))
}

/// keyed_stmt! input: an optional `ident;` prefix + a statement block
struct KeyedStmtInput {
    ctx_ident: syn::Ident,
    block: syn::Block,
}
impl syn::parse::Parse for KeyedStmtInput {
    fn parse(input: syn::parse::ParseStream) -> syn::Result<Self> {
        if input.peek(syn::Ident) && input.peek2(syn::Token![;]) {
            let ctx_ident: syn::Ident = input.parse()?;
            input.parse::<syn::Token![;]>()?;
            let block: syn::Block = input.parse()?;
            Ok(KeyedStmtInput { ctx_ident, block })
        } else {
            let block: syn::Block = input.parse()?;
            Ok(KeyedStmtInput {
                ctx_ident: syn::Ident::new("ctx", proc_macro2::Span::call_site()),
                block,
            })
        }
    }
}

/// Lightweight composable-function macro: **injects no statement ids and does not replace remember/next_key** (unlike
/// #[composable]'s full injection; the compile-time replacement mechanism was dropped in the key-system finalization —
/// see docs/key-system-design.md §9) — only the RAII scope guard is injected.
/// Every statement containing ctx composition calls (remember/next_key/build…) must be marked with `keyed_stmt!`
/// to get a stable statement-level base — unmarked calls have no stable key source → runtime panic
/// (fail-fast, no silent degradation).
#[proc_macro_attribute]
pub fn composable_keyed(attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);
    let ItemFn {
        attrs,
        vis,
        modifiers,
        sig,
        block,
    } = input;

    let attr_ident = parse_ctx_ident(attr.into());
    let ctx_ident = sig
        .inputs
        .iter()
        .find_map(|arg| match arg {
            syn::FnArg::Typed(pat_type) => match &*pat_type.pat {
                syn::Pat::Ident(pat_ident) if pat_ident.ident == attr_ident => {
                    Some(pat_ident.ident.clone())
                }
                _ => None,
            },
            _ => None,
        })
        .unwrap_or_else(|| {
            panic!(
                "#[composable_keyed({})] 函数必须有一个名为 `{}` 的参数",
                attr_ident, attr_ident
            )
        });

    let sig_str = quote!(#sig).to_string();
    let span = proc_macro::Span::call_site();
    let loc = format!("{}:{}", span.line(), span.column());
    let fn_hash = fnv64(&format!("{sig_str}@{loc}"));
    let start = quote! { let __composable_scope = #ctx_ident.start_scope_callchain(#fn_hash); };

    // Lightweight mode: no statement id injection — the function body stays as-is (remember/next_key take per-base runtime
    // sequence numbers from the scope's stable base; component calls (build) must be marked with keyed_stmt!
    // to get statement ids — an unmarked component call has no stable source inside next_key → runtime
    // panic (fail-fast))
    let mut new_stmts = vec![syn::parse2::<Stmt>(start).unwrap()];
    new_stmts.extend(block.stmts.clone());

    let new_block = syn::Block {
        brace_token: block.brace_token,
        stmts: new_stmts,
    };
    // Same as #[composable]: rebuild the item so syn 3's FnModifiers is emitted via ToTokens.
    let new_item = syn::ItemFn {
        attrs,
        vis,
        modifiers,
        sig,
        block: Box::new(new_block),
    };
    TokenStream::from(quote!(#new_item))
}

/// Shared root-closure transformation logic: injects start_scope_keyed + statement-level keys + end_scope.
fn transform_root_closure(input: proc_macro::TokenStream) -> proc_macro2::TokenStream {
    // Root scope key: a fixed constant (the app's single root entry — no cross-module collision problem)
    let root_hash = 0xA11C_E0F0_0000_0001u64; // dedicated to the app_root root entry (full 64 bits)
    transform_root_closure_with_hash(input, root_hash)
}

fn transform_root_closure_with_hash(
    input: proc_macro::TokenStream,
    root_hash: u64,
) -> proc_macro2::TokenStream {
    let closure = syn::parse::<syn::ExprClosure>(input)
        .expect("app_root!/run_app!/compose! 需要一个闭包参数（|ctx| { ... }）");
    // Validate: a single parameter named ctx (consistent with the run_app signature) — accepts both `|ctx|` and `|ctx: &mut ComposeCtx|`
    let ctx_ident = closure
        .inputs
        .iter()
        .find_map(|arg| match arg {
            syn::Pat::Ident(pat_ident) if pat_ident.ident == "ctx" => Some(pat_ident.ident.clone()),
            // Parameter with a type annotation (Pat::Type) — unwrap the inner ident
            syn::Pat::Type(pt) => match &*pt.pat {
                syn::Pat::Ident(pat_ident) if pat_ident.ident == "ctx" => {
                    Some(pat_ident.ident.clone())
                }
                _ => None,
            },
            _ => None,
        })
        .expect("app_root! 闭包必须有一个名为 `ctx` 的参数（如 |ctx| { ... }）");

    // Take the closure body's Block statements (the Box<Block> field auto-derefs)
    let body_stmts = match &*closure.body {
        syn::Expr::Block(b) => b.block.stmts.clone(),
        _other => panic!("app_root! 闭包体必须是块表达式（|ctx| {{ ... }}）"),
    };
    let brace_token = match &*closure.body {
        syn::Expr::Block(b) => b.block.brace_token,
        _ => unreachable!(),
    };

    // Statement-level key injection (same as #[composable] — recursion covers content closures;
    // remember/next_key compile-time replacement uses root_hash as the fn_hash)
    let mut stmt_counter: u32 = 0;
    let injected = inject_stmt_ids(body_stmts, &ctx_ident, &mut stmt_counter);
    let start = quote! { let __app_root_scope = #ctx_ident.start_scope_guarded(#root_hash); };

    let mut new_stmts = vec![syn::parse2::<Stmt>(start).unwrap()];
    new_stmts.extend(injected);

    let new_block = syn::Block {
        brace_token,
        stmts: new_stmts,
    };

    // Rebuild the closure (keep captures/attributes, replace body with the injected block)
    let mut out_closure = closure;
    *out_closure.body = syn::Expr::Block(syn::ExprBlock {
        attrs: Vec::new(),
        label: None,
        block: new_block,
    });
    quote!(#out_closure)
}

#[cfg(test)]
mod inject_tests {
    use super::*;

    fn ctx_ident() -> syn::Ident {
        syn::Ident::new("ctx", proc_macro2::Span::call_site())
    }

    /// Regression guard: a content closure (single ctx parameter) must be injected (nested enter_stmt) —
    /// if the unified injection point in inject_nested is removed by mistake, closure-body keys degrade to path hashing (structure-change drift would recur)
    #[test]
    fn test_content_closure_body_injected() {
        let body: syn::Block = syn::parse_quote!({
            Column::new().build(ctx, |ctx| {
                Text::new("a").build(ctx);
            });
        });
        let mut counter = 0;
        let stmts = inject_stmt_ids(body.stmts, &ctx_ident(), &mut counter);
        let out = quote!(#(#stmts)*).to_string();
        let n = out.matches("enter_stmt").count();
        assert!(
            n >= 2,
            "顶层 + content 闭包体都应注入 enter_stmt（实际 {n}）——嵌套注入丢失"
        );
    }

    /// Regression guard: a build inside an if branch (a semicolon-terminated statement) must be injected too (control-flow recursion)
    #[test]
    fn test_if_branch_injected() {
        let body: syn::Block = syn::parse_quote!({
            if cond {
                Text::new("a").build(ctx);
            } else {
                Text::new("b").build(ctx);
            };
        });
        let mut counter = 0;
        let stmts = inject_stmt_ids(body.stmts, &ctx_ident(), &mut counter);
        let out = quote!(#(#stmts)*).to_string();
        let n = out.matches("enter_stmt").count();
        assert!(n >= 3, "顶层（带分号非尾）+ if 两分支都应注入（实际 {n}）");
    }

    /// Regression guard: a closure nested in a let init (content) must be injected too
    #[test]
    fn test_let_init_closure_injected() {
        let body: syn::Block = syn::parse_quote!({
            let x = Column::new().build(ctx, |ctx| {
                Text::new("a").build(ctx);
            });
        });
        let mut counter = 0;
        let stmts = inject_stmt_ids(body.stmts, &ctx_ident(), &mut counter);
        let out = quote!(#(#stmts)*).to_string();
        let n = out.matches("enter_stmt").count();
        assert!(n >= 2, "let init 内 content 闭包应注入（实际 {n}）");
    }

    /// Tail expression (no semicolon) is not wrapped — but inner blocks are still injected
    #[test]
    fn test_tail_expr_not_wrapped_but_inner_injected() {
        let body: syn::Block = syn::parse_quote!({
            let v = if c { 1 } else { 2 };
            v
        });
        let mut counter = 0;
        let stmts = inject_stmt_ids(body.stmts, &ctx_ident(), &mut counter);
        let out = quote!(#(#stmts)*).to_string();
        // Smart injection: let v = if c {...} is pure computation (no ctx) — not injected (zero guards)
        assert!(
            !out.contains("enter_stmt"),
            "纯计算语句不应注入（实际含 enter_stmt）"
        );
    }
}

#[cfg(test)]
mod inject_tests_extra {

    use super::*;

    fn ctx_ident() -> syn::Ident {
        syn::Ident::new("ctx", proc_macro2::Span::call_site())
    }

    fn enter_count(body: syn::Block) -> usize {
        let mut counter = 0;
        let stmts = inject_stmt_ids(body.stmts, &ctx_ident(), &mut counter);
        quote!(#(#stmts)*).to_string().matches("enter_stmt").count()
    }

    #[test]
    fn test_match_arm_body_injected() {
        let body: syn::Block = syn::parse_quote!({
            match mode {
                0 => {
                    Text::new("a").build(ctx);
                }
                _ => {
                    Text::new("b").build(ctx);
                }
            };
        });
        let n = enter_count(body);
        assert!(n >= 3, "顶层 + 两臂体都应注入（实际 {n}）");
    }

    /// A `for` loop statement gets a guard of its own, and so does the body inside it.
    ///
    /// The trailing statement is load-bearing. A loop written last in a block is that block's tail
    /// expression, and a tail expression is deliberately left unwrapped (a wrapper would turn the
    /// block's value into `()`), so only the loop body would be injected. This test used to end on
    /// the loop and asserted the guard anyway, which is why it failed.
    #[test]
    fn test_for_body_injected() {
        let body: syn::Block = syn::parse_quote!({
            for i in 0..5 {
                Text::new("x").build(ctx);
            }
            let after = 1;
        });
        let n = enter_count(body);
        assert!(n >= 2, "顶层的 for 语句与循环体都应注入（实际 {n}）");
    }

    #[test]
    fn test_nested_closure_injected() {
        // a content closure inside a content closure — double-layer injection
        let body: syn::Block = syn::parse_quote!({
            Column::new().build(ctx, |ctx| {
                Row::new().build(ctx, |ctx| {
                    Text::new("x").build(ctx);
                });
            });
        });
        let n = enter_count(body);
        assert!(n >= 3, "顶层 + 外层闭包 + 内层闭包都应注入（实际 {n}）");
    }

    #[test]
    fn test_let_else_diverge_injected() {
        let body: syn::Block = syn::parse_quote!({
            let Some(x) = opt else {
                return;
            };
        });
        let n = enter_count(body);
        // Smart injection: let-else is pure computation (no ctx) — not injected
        assert_eq!(n, 0, "纯计算 let-else 不应注入（实际 {n}）");
    }

    /// Smart injection: pure computation statements are not injected (zero guards) — only statements containing ctx composition calls are
    #[test]
    fn test_smart_inject_skips_pure_calc() {
        let body: syn::Block = syn::parse_quote!({
            let doubled = w * 2.0;
            let label = format!("{:.1}", doubled);
            Text::new("x").build(ctx);
            let a = ctx.remember(|| 0);
        });
        let mut counter = 0;
        let stmts = inject_stmt_ids(body.stmts, &ctx_ident(), &mut counter);
        let out = quote!(#(#stmts)*).to_string();
        assert_eq!(
            out.matches("enter_stmt").count(),
            2,
            "纯计算语句不应注入——只注入含 ctx 的语句（实际 enter_stmt={}）",
            out.matches("enter_stmt").count()
        );
        assert!(
            !out.contains("let doubled = {"),
            "纯计算 let 不应被 guard 块包裹"
        );
    }

    /// Statements inside a keyed_stmt! block must be injected recursively (the attribute macro cannot see function-like macro
    /// contents — keyed_stmt injects them itself when expanding): side-by-side components get different statement ids (offset
    /// numbering — starting from the call-site location hash), so instance isolation does not collide.
    #[test]
    fn test_keyed_stmt_block_injects_inner() {
        let body: syn::Block = syn::parse_quote!({
            Text::new("a").build(ctx);
            Text::new("b").build(ctx);
        });
        let loc_hash = 0x12345678u64;
        let mut counter = (loc_hash as u32).wrapping_add(1);
        let stmts = inject_stmt_ids(body.stmts, &ctx_ident(), &mut counter);
        let out = quote!(#(#stmts)*).to_string();
        assert_eq!(
            out.matches("enter_stmt").count(),
            2,
            "块内两条 build 都应注入 enter_stmt（实际 {}）",
            out.matches("enter_stmt").count()
        );
        // The two statement ids are numbered from the offset (fnv(loc)+1) and differ (instance isolation for side-by-side components;
        // no collision with keyed_stmt's own enter_stmt(fnv(loc))) —
        // quote pretty-printing puts a space between the method name and the parentheses (`enter_stmt (id`), so assert by the numeric segment
        let first = (loc_hash as u32).wrapping_add(1);
        let second = (loc_hash as u32).wrapping_add(2);
        assert!(
            out.contains(&format!("{first}u32")),
            "第一条语句 id 应为 offset+1 起（实际 {out}）"
        );
        assert!(
            out.contains(&format!("{second}u32")),
            "第二条语句 id 应递增（实际 {out}）"
        );
        // statements inside a nested content closure are injected too (different ids — the counter keeps incrementing)
        let body: syn::Block = syn::parse_quote!({
            Row::new().build(ctx, |ctx| {
                Icon::svg_path("M0 0h1v1z").build(ctx);
            });
        });
        let mut counter = (loc_hash as u32).wrapping_add(1);
        let stmts = inject_stmt_ids(body.stmts, &ctx_ident(), &mut counter);
        let out = quote!(#(#stmts)*).to_string();
        assert_eq!(
            out.matches("enter_stmt").count(),
            2,
            "顶层 Row + 闭包内 Icon 都应注入（实际 {}）",
            out.matches("enter_stmt").count()
        );
    }
}
