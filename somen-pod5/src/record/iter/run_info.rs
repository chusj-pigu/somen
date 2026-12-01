use crate::{
    file::{BatchRowIndex, FileRowIndex, table::TableAccessError},
    io::reader::{
        BatchRefOf, ConcurrencyMode, InitialBatchRef, Pod5Context, Pod5ContextHandle,
        Pod5ContextHandleOf, ReferenceModel,
    },
    record::{
        RunInfoRecord,
        batch::{BatchIndexLookup, columns::RunInfoColumns},
    },
};

pub trait RunInfoIterContract<M: ConcurrencyMode> {}

/// Iterates the [`RunInfoRecord`]s of a `RunInfoBatch`, in row order.
pub struct RunInfoIter<M: ConcurrencyMode> {
    batch_ref: BatchRefOf<M, RunInfoColumns>,
    context: Pod5ContextHandleOf<M, RunInfoColumns>,
    cursor: u32,
    len: u32,
}

impl<M: ConcurrencyMode> RunInfoIter<M> {
    pub(crate) fn new(
        batch_ref: BatchRefOf<M, RunInfoColumns>,
        context: Pod5ContextHandleOf<M, RunInfoColumns>,
    ) -> Self {
        let len = u32::try_from(batch_ref.as_record_batch().num_rows()).unwrap_or(u32::MAX);
        Self {
            batch_ref,
            context,
            cursor: 0,
            len,
        }
    }
}

impl<M: ConcurrencyMode> Iterator for RunInfoIter<M> {
    type Item = RunInfoRecord<M::InitialReferenceModel<RunInfoColumns>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.cursor >= self.len {
            return None;
        }
        let row = BatchRowIndex::new(self.cursor);
        self.cursor += 1;
        Some(RunInfoRecord::new(
            self.batch_ref.clone(),
            row,
            self.context.clone(),
        ))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = (self.len - self.cursor) as usize;
        (remaining, Some(remaining))
    }
}

impl<M: ConcurrencyMode> RunInfoIterContract<M> for RunInfoIter<M> {}

/// An iterator over run-info table rows.
pub trait RunInfoTableIterContract<M: ConcurrencyMode>:
    Iterator<Item = Result<RunInfoRecord<M::InitialReferenceModel<RunInfoColumns>>, TableAccessError>>
{
}

/// Iterates run-info records in file-row order.
pub struct RunInfoTableIter<M: ConcurrencyMode> {
    context: M::RefCounted<Pod5Context<M>>,
    lookup: M::RefCounted<BatchIndexLookup>,
    next: u64,
    end: u64,
}

impl<M: ConcurrencyMode> RunInfoTableIter<M> {
    pub(crate) fn new(
        context: M::RefCounted<Pod5Context<M>>,
        lookup: M::RefCounted<BatchIndexLookup>,
    ) -> Self {
        Self {
            end: lookup.total_rows(),
            context,
            lookup,
            next: 0,
        }
    }

    fn record_at(
        &self,
        index: FileRowIndex,
    ) -> Result<RunInfoRecord<M::InitialReferenceModel<RunInfoColumns>>, TableAccessError> {
        let batch_index = self
            .lookup
            .search(index)
            .ok_or(TableAccessError::RowOutOfBounds(index))?;
        let (batch_start, _) = self
            .lookup
            .get(batch_index)
            .ok_or(TableAccessError::RowOutOfBounds(index))?;
        let row = index
            .local(batch_start)
            .ok_or(TableAccessError::RowOutOfBounds(index))?;
        let batch = self
            .context
            .batch_registry()
            .load_run_info_batch(batch_index)
            .map_err(TableAccessError::from)?;
        let shared =
            <BatchRefOf<M, RunInfoColumns> as InitialBatchRef<RunInfoColumns>>::share(Ok(batch));
        let source =
            <BatchRefOf<M, RunInfoColumns> as InitialBatchRef<RunInfoColumns>>::from_shared(shared)
                .map_err(|_| TableAccessError::ReferenceConstruction)?;
        let context = <<M::InitialReferenceModel<RunInfoColumns> as ReferenceModel>::Pod5ContextHandle as Pod5ContextHandle<M>>::new(
            self.context.clone(),
        );
        Ok(RunInfoRecord::new(
            source,
            BatchRowIndex::new(row.value()),
            context,
        ))
    }
}

impl<M: ConcurrencyMode> Iterator for RunInfoTableIter<M> {
    type Item = Result<RunInfoRecord<M::InitialReferenceModel<RunInfoColumns>>, TableAccessError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next == self.end {
            return None;
        }
        let index = FileRowIndex::new(self.next);
        self.next += 1;
        Some(self.record_at(index))
    }
}

impl<M: ConcurrencyMode> RunInfoTableIterContract<M> for RunInfoTableIter<M> {}
