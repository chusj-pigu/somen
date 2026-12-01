// standard
use std::{
    cell::Cell,
    error::Error,
    fmt::{self, Display, Formatter},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
// third party
use arc_swap::ArcSwapOption;
// local
use crate::{
    io::reader::{
        Atomic, BatchRefOf, ConcurrencyMode, ErrorRefOf, GuardBatchRef, GuardErrorRef,
        InitialBatchRef, Local, RcBatchRef, RcErrorRef,
    },
    record::batch::{BatchResult, internal::BatchColumns},
};
/// The expected number of times a batch will be acquired.
///
/// This value is computed before iteration begins and is
/// used to initialize [`BatchUsageTrackers`](BatchRefTracker).
// While a u32 would be sufficient for the count,
// this allows for the value to be a single word,
// and lets the value carry bit flags for the concurrent tracker.
#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Capacity(u64);
impl Capacity {
    /// The largest usage count representable by this type.
    pub const MAX: u64 = u64::MAX >> 3;

    /// The smallest usage count representable by this type.
    pub const MIN: u64 = 1u64;

    /// Bit mask for the load bit.
    pub const IS_LOADED: u64 = 1 << 63;

    /// Bit mask for the unload bit.
    pub const WAS_UNLOADED: u64 = 1 << 62;

    /// Bit mask for the lock bit.
    pub const IS_LOCKED: u64 = 1 << 61;

    /// Bit mask for the count bits.
    const COUNT_MASK: u64 = Self::MAX;

    /// Returns `Some(Capacity)`, or `None` if `capacity`
    /// exceeds [`Self::MAX`] or is `0`.
    pub fn new(capacity: u64) -> Option<Self> {
        if capacity > Self::MAX {
            return None;
        }
        if capacity < Self::MIN {
            return None;
        }
        Some(Self(capacity))
    }

    /// Builds a `Capacity` from a raw `u64` that may carry flag bits.
    ///
    /// Unlike [`Self::new`], no validation is performed: this is reserved
    /// for tracker-internal values whose high bits hold
    /// [`IS_LOADED`](Self::IS_LOADED)/[`WAS_UNLOADED`](Self::WAS_UNLOADED)/
    /// [`IS_LOCKED`](Self::IS_LOCKED) flags.
    pub(crate) fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    /// Returns whether the load was successfully logged.
    pub fn load(&mut self) -> bool {
        if self.is_loaded() {
            return false;
        }
        self.0 |= Self::IS_LOADED;
        true
    }

    /// Updates the capacity's unload bit to true.
    pub fn unload(&mut self) {
        self.0 |= Self::WAS_UNLOADED;
    }

    /// Returns whether the usage was succesfully logged.
    pub fn take(&mut self) -> bool {
        if self.is_exhausted() {
            return false;
        }
        self.0 = self.0.strict_sub(1);
        true
    }

    /// Returns the count of the capacity.
    pub fn count(&self) -> u64 {
        self.0 & Self::COUNT_MASK
    }

    /// Returns whether the data is currently loaded or not.
    pub fn is_loaded(&self) -> bool {
        self.0 & Self::IS_LOADED != 0
    }

    /// Returns whether the data was ever unloaded or not.
    pub fn was_unloaded(&self) -> bool {
        self.0 & Self::WAS_UNLOADED != 0
    }

    /// Returns whether the lock bit is set or not.
    pub fn is_locked(&self) -> bool {
        self.0 & Self::IS_LOCKED != 0
    }

    /// Returns whether the capacity is exhausted.
    pub fn is_exhausted(&self) -> bool {
        self.count() == 0
    }
}

impl From<Capacity> for u64 {
    fn from(capacity: Capacity) -> Self {
        capacity.0
    }
}

impl Display for Capacity {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "IS_LOADED: {}, WAS_UNLOADED: {}, IS_LOCKED: {}, usage count: {}",
            self.is_loaded(),
            self.was_unloaded(),
            self.is_locked(),
            self.count()
        )
    }
}

/// todo
#[derive(Debug, Copy, Clone)]
pub struct CapacityError;

impl Display for CapacityError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "Capacity already exhausted")
    }
}

impl Error for CapacityError {}

/// A trait defining the functions of the `UsageTrackers` used by the
/// [`BatchRegistry`](crate::file::distribution::batch_registry) to manage batches.
///
/// # Contract
///
/// A `BatchRefTracker` is a single-batch cache with a precomputed use budget
/// of `c = capacity.count()` total uses (`c >= 1`). Both implementations obey:
///
/// - [`with_capacity(c)`](Self::with_capacity) returns `Ok` for any valid
///   [`Capacity`]. The tracker starts *empty*: not loaded, not unloaded,
///   with its full count `c` remaining.
/// - [`set(batch)`](Self::set) stores the batch, marks it loaded, consumes
///   **one** use, and returns the batch ref plus a [`Capacity`] snapshot
///   whose [`count()`](Capacity::count) is the number of uses remaining
///   *after* this call (`c - 1`). If `c == 1`, the tracker immediately
///   unloads its stored pointer (the returned ref keeps the batch alive)
///   and the snapshot has [`was_unloaded()`](Capacity::was_unloaded) set.
/// - [`acquire()`](Self::acquire) returns `None` when the batch has never
///   been set (the caller should then call `set`; for the atomic tracker
///   exactly one concurrent caller observes `None` and becomes the setter,
///   others wait for the set to complete). After `set`, each call returns a
///   ref, consumes one use, and returns a snapshot of the remaining count
///   after this call. The call that consumes the final use unloads the
///   stored pointer and its snapshot has `was_unloaded()` set.
/// - In total, exactly `c` refs are handed out: one by `set` and `c - 1`
///   by `acquire`. Exceeding the budget is a caller contract violation
///   and may panic via `unreachable!`.
/// - Batches stored as `Err` take the error-ref path
///   ([`RcErrorRef`]/[`GuardErrorRef`]); use accounting proceeds identically.
pub trait BatchRefTracker<M: ConcurrencyMode, C: BatchColumns> {
    /// Creates a new `BatchRefTracker` with a budget of
    /// `capacity.count()` total uses. The tracker starts empty.
    fn with_capacity(capacity: Capacity) -> Result<Self, CapacityError>
    where
        Self: Sized;

    /// Stores the batch, marks it loaded, consumes one use, and returns
    /// the batch ref plus a [`Capacity`] snapshot of the remaining uses.
    ///
    /// # Panics
    ///
    /// Panics if the tracker is already set or has previously been unloaded.
    fn set(
        &self,
        result: BatchResult<M, C>,
    ) -> Result<(BatchRefOf<M, C>, Capacity), ErrorRefOf<M, C>>;

    /// Returns `None` if the batch has never been set, otherwise returns
    /// a batch ref plus a [`Capacity`] snapshot of the remaining uses,
    /// consuming one use. Consuming the final use unloads the stored pointer.
    ///
    /// # Panics
    ///
    /// Panics if the tracker has already exhausted its use budget.
    fn acquire(&self) -> Option<Result<(BatchRefOf<M, C>, Capacity), ErrorRefOf<M, C>>>;
}

/// A non-thread-safe batch [`UsageTracker`](BatchRefTracker).
///
/// This type is neither `Send` nor `Sync`.
pub struct RcBatchRefTracker<C: BatchColumns> {
    pointer: Cell<Option<Rc<BatchResult<Local, C>>>>,
    capacity: Cell<Option<Capacity>>,
}

impl<C: BatchColumns> BatchRefTracker<Local, C> for RcBatchRefTracker<C> {
    fn with_capacity(capacity: Capacity) -> Result<Self, CapacityError> {
        // Any valid Capacity (count >= 1) is acceptable; the use consumed
        // by `set` is accounted for in `set` itself.
        Ok(Self {
            pointer: Cell::new(None),
            capacity: Cell::new(Some(capacity)),
        })
    }

    fn set(
        &self,
        batch: BatchResult<Local, C>,
    ) -> Result<(RcBatchRef<C>, Capacity), RcErrorRef<C>> {
        let mut capacity = self.capacity.get().unwrap();
        if capacity.was_unloaded() {
            unreachable!("RcBatchUsageTracker state mismanagement: attempted set when unloaded")
        }
        if !capacity.load() {
            unreachable!("RcBatchUsageTracker state mismanagement: attempted set when already set")
        }
        if !capacity.take() {
            // setting the batch consumes one use
            unreachable!(
                "RcBatchUsageTracker state mismanagement: attempted set when capacity exhausted"
            )
        }
        let pointer = Rc::new(batch);
        if capacity.is_exhausted() {
            // The single use was consumed by this set:
            // never store the pointer, the returned ref keeps the batch alive.
            capacity.unload();
        } else {
            self.pointer.replace(Some(pointer.clone()));
        }
        self.capacity.replace(Some(capacity));
        match RcBatchRef::new(pointer) {
            Ok(rc_batch_ref) => Ok((rc_batch_ref, capacity)),
            Err(rc_error_ref) => Err(rc_error_ref),
        }
    }

    fn acquire(&self) -> Option<Result<(RcBatchRef<C>, Capacity), RcErrorRef<C>>> {
        let mut capacity = self.capacity.get().unwrap();
        if capacity.is_exhausted() {
            unreachable!(
                "RcBatchUsageTracker state mismanagement: attempted acquire when capacity exhausted"
            )
        }
        if !capacity.is_loaded() {
            if capacity.was_unloaded() {
                unreachable!(
                    "RcBatchUsageTracker state mismanagement: attempted acquire when unloaded"
                )
            }
            return None;
        }
        let pointer;
        if capacity.count() == 1 {
            pointer = self.pointer.replace(None)?;
            capacity.unload();
        } else {
            pointer = self.pointer.take()?;
            self.pointer.set(Some(pointer.clone()));
        }
        capacity.take();
        self.capacity.set(Some(capacity));
        match RcBatchRef::new(pointer) {
            Ok(rc_batch_ref) => Some(Ok((rc_batch_ref, capacity))),
            Err(rc_error_ref) => Some(Err(rc_error_ref)),
        }
    }
}

/// A thread-safe batch [`UsageTracker`](BatchRefTracker).
///
/// Provides lock-free reads and atomic replacement of the stored batch
///
/// This type is `Send + Sync`.
pub struct ArcBatchRefTracker<C: BatchColumns> {
    pointer: ArcSwapOption<BatchResult<Atomic, C>>,
    capacity: AtomicU64,
}

impl<C: BatchColumns> BatchRefTracker<Atomic, C> for ArcBatchRefTracker<C> {
    fn with_capacity(capacity: Capacity) -> Result<ArcBatchRefTracker<C>, CapacityError> {
        // Any valid Capacity (count >= 1) is acceptable; the use consumed
        // by `set` is accounted for in `set` itself.
        Ok(Self {
            pointer: ArcSwapOption::new(None),
            capacity: AtomicU64::new(capacity.into()),
        })
    }

    /*
    This is a *simplification*, but the ordering is safe with relaxed
    because the count operations are all on the same atomic value, so cannot be reordered.
    The block of count operations itself cannot leak over the pointer operations because
    they use SeqCst, which acts like a barrier in both reordering directions.
    */

    fn set(
        &self,
        batch: BatchResult<Atomic, C>,
    ) -> Result<(GuardBatchRef<C>, Capacity), GuardErrorRef<C>> {
        let val = self.capacity.load(Ordering::Relaxed);
        let capacity = Capacity::from_raw(val);
        if !capacity.is_locked() {
            unreachable!("ArcBatchUsageTracker state mismanagement: attempted set when not locked")
        }
        if capacity.is_loaded() {
            unreachable!("ArcBatchUsageTracker state mismanagement: attempted set when already set")
        }
        if capacity.was_unloaded() {
            unreachable!("ArcBatchUsageTracker state mismanagement: attempted set when unloaded")
        }
        let pointer = Arc::new(batch);
        self.pointer.store(Some(pointer));
        let guard = self.pointer.load();
        // Atomically set IS_LOADED, clear IS_LOCKED, and consume one use.
        // The bit values are known from the checks above, so a constant
        // wrapping delta performs all three updates in one atomic step.
        const SET_DELTA: u64 = Capacity::IS_LOADED
            .wrapping_sub(Capacity::IS_LOCKED)
            .wrapping_sub(1);
        let val = self.capacity.fetch_add(SET_DELTA, Ordering::Relaxed);
        let mut capacity = Capacity::from_raw(val.wrapping_add(SET_DELTA));
        if capacity.is_exhausted() {
            self.pointer.store(None);
            self.capacity
                .fetch_or(Capacity::WAS_UNLOADED, Ordering::Relaxed);
            capacity.unload();
        }
        match GuardBatchRef::new(guard) {
            Ok(guard_batch_ref) => Ok((guard_batch_ref, capacity)),
            Err(guard_error_ref) => Err(guard_error_ref),
        }
    }

    fn acquire(&self) -> Option<Result<(GuardBatchRef<C>, Capacity), GuardErrorRef<C>>> {
        let mut spins = 0u8;
        loop {
            let val = self.capacity.load(Ordering::Relaxed);
            let capacity = Capacity::from_raw(val);
            if capacity.is_exhausted() {
                unreachable!(
                    "ArcBatchUsageTracker state mismanagement: attempted acquire when exhausted"
                )
            }
            if capacity.was_unloaded() {
                unreachable!(
                    "ArcBatchUsageTracker state mismanagement: attempted acquire when unloaded"
                )
            }
            if capacity.is_loaded() {
                break;
            }
            if !capacity.is_locked() {
                // Race to become the setter: exactly one caller wins the
                // lock bit and returns None, signalling it should `set`.
                if self
                    .capacity
                    .compare_exchange_weak(
                        val,
                        val | Capacity::IS_LOCKED,
                        Ordering::Relaxed,
                        Ordering::Relaxed,
                    )
                    .is_ok()
                {
                    return None;
                }
                continue;
            }
            // Another thread holds the lock and is setting; wait for it.
            if spins < 50 {
                core::hint::spin_loop();
                spins += 1;
            } else {
                spins = 0;
                std::thread::yield_now();
            }
        }
        let guard = self.pointer.load();
        let val = self.capacity.fetch_sub(1, Ordering::Relaxed);
        let mut capacity = Capacity::from_raw(val.wrapping_sub(1));
        if capacity.is_exhausted() {
            self.pointer.store(None);
            self.capacity
                .fetch_or(Capacity::WAS_UNLOADED, Ordering::Relaxed);
            capacity.unload()
        }
        match GuardBatchRef::new(guard) {
            Ok(guard_batch_ref) => Some(Ok((guard_batch_ref, capacity))),
            Err(guard_error_ref) => Some(Err(guard_error_ref)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        file::FileRowIndex,
        record::batch::{BatchError, TableName, columns::ReadColumns},
    };

    /// Builds a `BatchResult` through the `Err` variant.
    ///
    /// Constructing a real `BatchCore` requires an Arrow `RecordBatch`,
    /// a `ByteRange`, and a file-backed `Arc<Mmap>` (`Mmap` is
    /// crate-private and file-backed), which is impractical in a unit
    /// test. The `Err` path exercises the exact same tracker state
    /// machine through `RcErrorRef`/`GuardErrorRef`; use accounting is
    /// identical for `Ok` and `Err` batches.
    fn err_batch<M: ConcurrencyMode>() -> BatchResult<M, ReadColumns> {
        Err(BatchError::OutOfBounds(
            FileRowIndex::new(0),
            TableName::Read,
        ))
    }

    fn cap(count: u64) -> Capacity {
        Capacity::new(count).unwrap()
    }

    impl<C: BatchColumns> RcBatchRefTracker<C> {
        /// Test-only snapshot of the tracker's capacity state.
        fn snapshot(&self) -> Capacity {
            self.capacity.get().unwrap()
        }
    }

    impl<C: BatchColumns> ArcBatchRefTracker<C> {
        /// Test-only snapshot of the tracker's capacity state.
        fn snapshot(&self) -> Capacity {
            Capacity::from_raw(self.capacity.load(Ordering::Relaxed))
        }
    }

    // --- Capacity state machine ---

    #[test]
    fn capacity_new_bounds() {
        assert!(Capacity::new(0).is_none());
        assert!(Capacity::new(1).is_some());
        assert!(Capacity::new(Capacity::MAX).is_some());
        assert!(Capacity::new(Capacity::MAX + 1).is_none());
        assert!(Capacity::new(u64::MAX).is_none());
    }

    #[test]
    fn capacity_flags_and_count() {
        let mut c = cap(3);
        assert!(!c.is_loaded());
        assert!(!c.was_unloaded());
        assert!(!c.is_locked());
        assert_eq!(c.count(), 3);

        assert!(c.load());
        assert!(c.is_loaded());
        assert!(!c.load(), "second load must fail");
        assert_eq!(c.count(), 3, "load must not change the count");

        assert!(c.take());
        assert!(c.take());
        assert!(c.take());
        assert_eq!(c.count(), 0);
        assert!(c.is_exhausted());
        assert!(!c.take(), "take on exhausted must fail");

        c.unload();
        assert!(c.was_unloaded());
        assert!(c.is_loaded(), "unload must not clear the load bit");
    }

    #[test]
    fn capacity_from_raw_keeps_flag_bits() {
        let raw = Capacity::IS_LOADED | Capacity::IS_LOCKED | 5;
        let c = Capacity::from_raw(raw);
        assert!(c.is_loaded());
        assert!(c.is_locked());
        assert!(!c.was_unloaded());
        assert_eq!(c.count(), 5);
    }

    // --- RcBatchRefTracker ---

    #[test]
    fn rc_with_capacity_accepts_valid_counts() {
        for count in [1, 2, 64] {
            let tracker = RcBatchRefTracker::<ReadColumns>::with_capacity(cap(count))
                .unwrap_or_else(|_| panic!("count {count} must be accepted"));
            let snapshot = tracker.snapshot();
            assert_eq!(snapshot.count(), count);
            assert!(!snapshot.is_loaded(), "tracker must start empty");
            assert!(!snapshot.was_unloaded());
        }
    }

    #[test]
    fn rc_acquire_before_set_is_none() {
        let tracker = RcBatchRefTracker::<ReadColumns>::with_capacity(cap(2)).unwrap();
        assert!(tracker.acquire().is_none());
        // still None: acquire before set must not consume uses
        assert!(tracker.acquire().is_none());
        assert_eq!(tracker.snapshot().count(), 2);
    }

    #[test]
    fn rc_set_consumes_one_use_and_unloads_at_one() {
        let tracker = RcBatchRefTracker::<ReadColumns>::with_capacity(cap(1)).unwrap();
        let result = tracker.set(err_batch());
        assert!(result.is_err(), "Err batch must take the error-ref path");
        let snapshot = tracker.snapshot();
        assert_eq!(snapshot.count(), 0);
        assert!(snapshot.is_loaded());
        assert!(snapshot.was_unloaded(), "c == 1 must unload on set");
    }

    #[test]
    fn rc_set_then_acquire_consumes_exactly_c_uses() {
        for count in [2u64, 64] {
            let tracker = RcBatchRefTracker::<ReadColumns>::with_capacity(cap(count)).unwrap();
            assert!(tracker.set(err_batch()).is_err());
            let snapshot = tracker.snapshot();
            assert_eq!(snapshot.count(), count - 1, "set must consume one use");
            assert!(snapshot.is_loaded());
            assert!(!snapshot.was_unloaded());
            for remaining in (0..count - 1).rev() {
                let result = tracker
                    .acquire()
                    .expect("batch is set, acquire must return Some");
                assert!(result.is_err(), "Err batch must take the error-ref path");
                let snapshot = tracker.snapshot();
                assert_eq!(snapshot.count(), remaining);
                assert_eq!(
                    snapshot.was_unloaded(),
                    remaining == 0,
                    "must unload exactly when the final use is consumed"
                );
            }
        }
    }

    // --- ArcBatchRefTracker ---

    #[test]
    fn arc_with_capacity_accepts_valid_counts() {
        for count in [1, 2, 64] {
            let tracker = ArcBatchRefTracker::<ReadColumns>::with_capacity(cap(count))
                .unwrap_or_else(|_| panic!("count {count} must be accepted"));
            let snapshot = tracker.snapshot();
            assert_eq!(snapshot.count(), count);
            assert!(!snapshot.is_loaded(), "tracker must start empty");
            assert!(!snapshot.was_unloaded());
            assert!(!snapshot.is_locked());
        }
    }

    #[test]
    fn arc_acquire_before_set_is_none_once() {
        let tracker = ArcBatchRefTracker::<ReadColumns>::with_capacity(cap(2)).unwrap();
        assert!(
            tracker.acquire().is_none(),
            "first acquire elects the setter"
        );
        assert!(tracker.snapshot().is_locked());
        // The caller is now obligated to set; do so and verify.
        assert!(tracker.set(err_batch()).is_err());
        let snapshot = tracker.snapshot();
        assert_eq!(snapshot.count(), 1, "set must consume one use");
        assert!(snapshot.is_loaded());
        assert!(!snapshot.is_locked(), "set must release the lock");
    }

    #[test]
    fn arc_set_consumes_one_use_and_unloads_at_one() {
        let tracker = ArcBatchRefTracker::<ReadColumns>::with_capacity(cap(1)).unwrap();
        assert!(tracker.acquire().is_none());
        assert!(tracker.set(err_batch()).is_err());
        let snapshot = tracker.snapshot();
        assert_eq!(snapshot.count(), 0);
        assert!(snapshot.is_loaded());
        assert!(snapshot.was_unloaded(), "c == 1 must unload on set");
    }

    #[test]
    fn arc_set_then_acquire_consumes_exactly_c_uses() {
        for count in [2u64, 64] {
            let tracker = ArcBatchRefTracker::<ReadColumns>::with_capacity(cap(count)).unwrap();
            assert!(tracker.acquire().is_none());
            assert!(tracker.set(err_batch()).is_err());
            assert_eq!(tracker.snapshot().count(), count - 1);
            for remaining in (0..count - 1).rev() {
                let result = tracker
                    .acquire()
                    .expect("batch is set, acquire must return Some");
                assert!(result.is_err(), "Err batch must take the error-ref path");
                let snapshot = tracker.snapshot();
                assert_eq!(snapshot.count(), remaining);
                assert_eq!(
                    snapshot.was_unloaded(),
                    remaining == 0,
                    "must unload exactly when the final use is consumed"
                );
            }
        }
    }

    #[test]
    fn arc_concurrent_acquire_total_uses_equals_capacity() {
        use std::sync::atomic::AtomicUsize;

        const THREADS: u64 = 8;
        const USES_PER_THREAD: u64 = 16;
        const TOTAL: u64 = THREADS * USES_PER_THREAD;

        let tracker = ArcBatchRefTracker::<ReadColumns>::with_capacity(cap(TOTAL)).unwrap();
        let successes = AtomicUsize::new(0);
        let setters = AtomicUsize::new(0);

        std::thread::scope(|scope| {
            for _ in 0..THREADS {
                scope.spawn(|| {
                    for _ in 0..USES_PER_THREAD {
                        match tracker.acquire() {
                            // This thread was elected the setter.
                            None => {
                                setters.fetch_add(1, Ordering::Relaxed);
                                assert!(tracker.set(err_batch()).is_err());
                            }
                            Some(result) => assert!(result.is_err()),
                        }
                        successes.fetch_add(1, Ordering::Relaxed);
                    }
                });
            }
        });

        assert_eq!(
            successes.load(Ordering::Relaxed) as u64,
            TOTAL,
            "exactly c uses must succeed"
        );
        assert_eq!(
            setters.load(Ordering::Relaxed),
            1,
            "exactly one thread is elected the setter"
        );
        let snapshot = tracker.snapshot();
        assert!(snapshot.is_exhausted());
        assert!(snapshot.was_unloaded());
    }
}
