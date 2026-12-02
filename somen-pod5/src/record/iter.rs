//! todo: iter module doc

mod read;
mod run_info;
mod signal;

pub use self::{
    read::{ReadIter, ReadIterContract, ReadTableIter, ReadTableIterContract},
    run_info::{RunInfoIter, RunInfoIterContract, RunInfoTableIter, RunInfoTableIterContract},
    signal::{
        ReadSignalBufferIter, ReadSignalBufferIterContract, SignalBufferIter,
        SignalBufferIterContract, SignalIter, SignalIterContract,
    },
};

mod cursor {
    use crate::{
        file::{BatchRowIndex, FileRowIndex, table::TableAccessError},
        io::reader::{BatchRefOf, ConcurrencyMode, InitialBatchRef},
        record::batch::{BatchIndex, BatchIndexLookup, BatchResult, internal::BatchColumns},
    };

    /// Keeps the batch that holds the most recently visited row.
    ///
    /// Table iterators visit rows in order, so each batch is decoded once
    /// instead of once per row.
    pub(crate) struct BatchCursor<M: ConcurrencyMode, C: BatchColumns> {
        current: Option<(u64, u64, BatchRefOf<M, C>)>,
    }

    impl<M: ConcurrencyMode, C: BatchColumns> BatchCursor<M, C> {
        pub(crate) fn new() -> Self {
            Self { current: None }
        }

        /// Returns the batch reference and in-batch row for `index`, loading
        /// the batch with `load` only when `index` leaves the cached batch.
        pub(crate) fn locate(
            &mut self,
            lookup: &BatchIndexLookup,
            index: FileRowIndex,
            load: impl FnOnce(BatchIndex) -> BatchResult<M, C>,
        ) -> Result<(BatchRefOf<M, C>, BatchRowIndex), TableAccessError> {
            let value = index.value();
            if let Some((start, end, batch)) = &self.current
                && (*start..*end).contains(&value)
            {
                let row = u32::try_from(value - start)
                    .map_err(|_| TableAccessError::RowOutOfBounds(index))?;
                return Ok((batch.clone(), BatchRowIndex::new(row)));
            }

            let batch_index = lookup
                .search(index)
                .ok_or(TableAccessError::RowOutOfBounds(index))?;
            let (batch_start, count) = lookup
                .get(batch_index)
                .ok_or(TableAccessError::RowOutOfBounds(index))?;
            let row = index
                .local(batch_start)
                .ok_or(TableAccessError::RowOutOfBounds(index))?;
            let batch = load(batch_index).map_err(TableAccessError::from)?;
            let shared = <BatchRefOf<M, C> as InitialBatchRef<C>>::share(Ok(batch));
            let source = <BatchRefOf<M, C> as InitialBatchRef<C>>::from_shared(shared)
                .map_err(|_| TableAccessError::ReferenceConstruction)?;
            let start = batch_start.value();
            self.current = Some((start, start + count.value(), source.clone()));
            Ok((source, BatchRowIndex::new(row.value())))
        }
    }
}

pub(crate) use self::cursor::BatchCursor;
