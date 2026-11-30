use super::*;

// ═══════════════════════════════════════════════════════════
// DerivedValue<T> — a cached derived expression (Compose `derivedStateOf`)
// ═══════════════════════════════════════════════════════════

/// A derived value: `&State<f32>` arithmetic or any other expression over states.
///
/// `get()` evaluates the closure once and then reuses that result until one of the states the
/// closure read is written. Every read re-registers the caller as a dependent of exactly those
/// states, so invalidation is unchanged: a write still dirties the composition or measurement that
/// read this value.
///
/// Two cases gain nothing: a value constructed fresh in each composition (the common
/// `&alpha * 200.0 + 50.0` spelling) starts with an empty cache, and `peek()` never caches.
///
/// A computation that reads no tracked state — one built only from `peek()` or from values captured
/// when it was constructed — is evaluated every time rather than cached, because no revision could
/// ever invalidate it.
///
/// Cheap to clone: clones share one cache.
pub struct DerivedValue<T> {
    inner: Arc<DerivedInner<T>>,
}

struct DerivedInner<T> {
    compute: Arc<dyn Fn() -> T + Send + Sync>,
    cache: Mutex<Option<DerivedCache<T>>>,
}

struct DerivedCache<T> {
    value: T,
    /// Every state the computation read, with the revision observed at the read.
    reads: Vec<(Arc<StateSignal>, u64)>,
}

impl<T> Clone for DerivedValue<T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<T> DerivedValue<T> {
    /// Build from a closure (Compose `derivedStateOf { }`).
    ///
    /// The closure must read through `State::get()`: `peek()` records no dependency, so a derived
    /// value built on it would neither invalidate nor revalidate. Values captured from the enclosing
    /// composition are not tracked either — pass a `State` when the value can change.
    pub fn new(f: impl Fn() -> T + Send + Sync + 'static) -> Self {
        Self {
            inner: Arc::new(DerivedInner {
                compute: Arc::new(f),
                cache: Mutex::new(None),
            }),
        }
    }
}

impl<T> DerivedValue<T> {
    /// Evaluate unconditionally, without touching the cache or registering dependencies.
    pub fn peek(&self) -> T {
        (self.inner.compute)()
    }
}

impl<T: Clone> DerivedValue<T> {
    /// Evaluate, reusing the cached result while every state it read is unchanged.
    ///
    /// Requires `T: Clone` because a hit returns a copy of the stored value. The bound is new with the
    /// cache: without it there was nothing to return.
    pub fn get(&self) -> T {
        self.inner.get()
    }
}

impl<T: Clone> DerivedInner<T> {
    fn get(&self) -> T {
        {
            let cache = self.cache.lock();
            if let Some(entry) = cache.as_ref()
                && entry
                    .reads
                    .iter()
                    .all(|(signal, revision)| signal.revision() == *revision)
            {
                // A cache hit still has to subscribe the caller: the computation that produced the
                // value is not running now, so its reads would otherwise go unrecorded for this frame.
                for (signal, _) in &entry.reads {
                    let _ = super::deps::register_dependency(signal.clone());
                }
                return entry.value.clone();
            }
        }
        // Computed without holding the lock: the closure is user code and may read other states.
        let (value, reads) = super::deps::capture_deps(|| (self.compute)());
        // A computation that tracked nothing cannot be validated later — every comparison would be
        // vacuously true and the value would never refresh. A closure that reads only `peek()`, or only
        // values captured from outside, lands here; it must stay uncached, which is what it was before.
        *self.cache.lock() = if reads.is_empty() {
            None
        } else {
            Some(DerivedCache {
                value: value.clone(),
                reads,
            })
        };
        value
    }
}

/// f32 派生值别名（算术运算符的返回类型）
pub type DerivedFloat = DerivedValue<f32>;

macro_rules! impl_derived_arith {
    ($trait:ident, $method:ident, $op:tt) => {
        impl std::ops::$trait<f32> for DerivedFloat {
            type Output = DerivedFloat;
            fn $method(self, rhs: f32) -> DerivedFloat {
                let inner = self.inner.clone();
                DerivedValue::new(move || inner.get() $op rhs)
            }
        }
        impl std::ops::$trait<f32> for &DerivedFloat {
            type Output = DerivedFloat;
            fn $method(self, rhs: f32) -> DerivedFloat {
                let inner = self.inner.clone();
                DerivedValue::new(move || inner.get() $op rhs)
            }
        }
        impl std::ops::$trait<f32> for &State<f32> {
            type Output = DerivedFloat;
            fn $method(self, rhs: f32) -> DerivedFloat {
                let s = self.clone();
                DerivedValue::new(move || s.get() $op rhs)
            }
        }
    };
}

impl_derived_arith!(Add, add, +);
impl_derived_arith!(Sub, sub, -);
impl_derived_arith!(Mul, mul, *);
impl_derived_arith!(Div, div, /);

/// 常数在左：`2.0 * alpha`
impl std::ops::Mul<&State<f32>> for f32 {
    type Output = DerivedFloat;
    fn mul(self, rhs: &State<f32>) -> DerivedFloat {
        let s = rhs.clone();
        DerivedValue::new(move || self * s.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn counted(source: State<f32>) -> (DerivedValue<f32>, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let derived = DerivedValue::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            source.get() * 2.0
        });
        (derived, calls)
    }

    #[test]
    fn get_reuses_the_value_until_a_source_changes() {
        let source = State::new(2.0f32);
        let (derived, calls) = counted(source.clone());

        assert_eq!(derived.get(), 4.0);
        assert_eq!(derived.get(), 4.0);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "the second read reuses the cache"
        );

        source.set(3.0);
        assert_eq!(derived.get(), 6.0);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "a write to a source invalidates the cache"
        );
    }

    #[test]
    fn peek_recomputes_without_touching_the_cache() {
        let source = State::new(2.0f32);
        let (derived, calls) = counted(source.clone());

        assert_eq!(derived.peek(), 4.0);
        assert_eq!(derived.peek(), 4.0);
        assert_eq!(calls.load(Ordering::SeqCst), 2, "peek never caches");

        assert_eq!(derived.get(), 4.0);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            3,
            "the first get still had to compute"
        );
        assert_eq!(derived.get(), 4.0);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn a_nested_derivation_sees_the_inner_source_change() {
        let source = State::new(1.0f32);
        let inner = DerivedValue::new({
            let source = source.clone();
            move || source.get() + 1.0
        });
        let outer = DerivedValue::new({
            let inner = inner.clone();
            move || inner.get() * 10.0
        });

        assert_eq!(outer.get(), 20.0);
        assert_eq!(outer.get(), 20.0);
        source.set(2.0);
        assert_eq!(outer.get(), 30.0);
    }

    #[test]
    fn a_composition_reading_the_derived_value_is_invalidated_by_its_source() {
        thread_local! {
            static RUNS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }

        #[crate::composable]
        fn host(ctx: &mut crate::runtime::composer::ComposeCtx, value: &DerivedValue<f32>) {
            RUNS.with(|runs| runs.set(runs.get() + 1));
            let seen = value.get();
            crate::components::text::Text::new(format!("{seen}")).build(ctx);
        }

        RUNS.with(|runs| runs.set(0));
        let source = State::new(1.0f32);
        let derived = DerivedValue::new({
            let source = source.clone();
            move || source.get() * 2.0
        });
        let mut composer = crate::runtime::composer::Composer::new();
        let constraints = crate::layout::constraints::Constraints::new(0.0, 800.0, 0.0, 600.0);

        composer.compose(|ctx| host(ctx, &derived));
        composer.layout(constraints);
        assert_eq!(RUNS.with(|runs| runs.get()), 1);

        source.set(2.0);
        composer.compose(|ctx| host(ctx, &derived));
        composer.layout(constraints);
        assert_eq!(
            RUNS.with(|runs| runs.get()),
            2,
            "a cached derived value still subscribes its reader to the sources"
        );
    }

    /// A closure that reads only `peek()` tracks nothing, so its result can never be validated. It must be
    /// recomputed on every `get()` instead of being cached forever.
    #[test]
    fn a_derivation_without_tracked_reads_is_never_cached() {
        let source = State::new(1.0f32);
        let peeked = source.clone();
        let derived = DerivedValue::new(move || peeked.peek() * 2.0);

        assert_eq!(derived.get(), 2.0);
        source.set(5.0);
        assert_eq!(
            derived.get(),
            10.0,
            "an untracked read cannot be validated, so it must re-evaluate"
        );
    }

    /// `peek` does not clone the stored value, so it must work for a type that is not `Clone`.
    #[test]
    fn peek_accepts_a_value_that_is_not_clone() {
        struct NotClone(u32);

        let derived = DerivedValue::new(|| NotClone(7));
        assert_eq!(derived.peek().0, 7);
    }
}
