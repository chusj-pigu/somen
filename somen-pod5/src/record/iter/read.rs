use crate::{
    file::{BatchRowIndex, FileRowIndex, table::TableAccessError},
    io::reader::{
        BatchRefOf, ConcurrencyMode, InitialBatchRef, Pod5Context, Pod5ContextHandle,
        Pod5ContextHandleOf, ReferenceModel,
    },
    record::{
        ReadRecord,
        batch::{BatchIndexLookup, columns::ReadColumns},
        internal::contracts::ReadRecordContract,
    },
};

pub trait ReadIterContract<M: ConcurrencyMode> {}

/// Iterates the [`ReadRecord`]s of a `ReadBatch`, in row order.
pub struct ReadIter<M: ConcurrencyMode> {
    batch_ref: BatchRefOf<M, ReadColumns>,
    context: Pod5ContextHandleOf<M, ReadColumns>,
    cursor: u32,
    len: u32,
}

impl<M: ConcurrencyMode> ReadIter<M> {
    pub(crate) fn new(
        batch_ref: BatchRefOf<M, ReadColumns>,
        context: Pod5ContextHandleOf<M, ReadColumns>,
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

impl<M: ConcurrencyMode> Iterator for ReadIter<M> {
    type Item = ReadRecord<M::InitialReferenceModel<ReadColumns>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.cursor >= self.len {
            return None;
        }
        let row = BatchRowIndex::new(self.cursor);
        self.cursor += 1;
        Some(ReadRecord::new(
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

impl<M: ConcurrencyMode> ReadIterContract<M> for ReadIter<M> {}

/// An iterator over read-table rows.
pub trait ReadTableIterContract<M: ConcurrencyMode>:
    Iterator<Item = Result<ReadRecord<M::InitialReferenceModel<ReadColumns>>, TableAccessError>>
{
}

/// Iterates read records in file-row order.
pub struct ReadTableIter<M: ConcurrencyMode> {
    context: M::RefCounted<Pod5Context<M>>,
    lookup: M::RefCounted<BatchIndexLookup>,
    next: u64,
    end: u64,
    acquisition_id: Option<String>,
}

impl<M: ConcurrencyMode> ReadTableIter<M> {
    pub(crate) fn new(
        context: M::RefCounted<Pod5Context<M>>,
        lookup: M::RefCounted<BatchIndexLookup>,
    ) -> Self {
        Self {
            end: lookup.total_rows(),
            context,
            lookup,
            next: 0,
            acquisition_id: None,
        }
    }

    pub(crate) fn for_acquisition(
        context: M::RefCounted<Pod5Context<M>>,
        lookup: M::RefCounted<BatchIndexLookup>,
        acquisition_id: String,
    ) -> Self {
        Self {
            acquisition_id: Some(acquisition_id),
            ..Self::new(context, lookup)
        }
    }

    fn record_at(
        &self,
        index: FileRowIndex,
    ) -> Result<ReadRecord<M::InitialReferenceModel<ReadColumns>>, TableAccessError> {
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
            .load_read_batch(batch_index)
            .map_err(TableAccessError::from)?;
        let shared = <BatchRefOf<M, ReadColumns> as InitialBatchRef<ReadColumns>>::share(Ok(batch));
        let source =
            <BatchRefOf<M, ReadColumns> as InitialBatchRef<ReadColumns>>::from_shared(shared)
                .map_err(|_| TableAccessError::ReferenceConstruction)?;
        let context = <<M::InitialReferenceModel<ReadColumns> as ReferenceModel>::Pod5ContextHandle as Pod5ContextHandle<M>>::new(
            self.context.clone(),
        );
        Ok(ReadRecord::new(
            source,
            BatchRowIndex::new(row.value()),
            context,
        ))
    }
}

impl<M: ConcurrencyMode> Iterator for ReadTableIter<M> {
    type Item = Result<ReadRecord<M::InitialReferenceModel<ReadColumns>>, TableAccessError>;

    fn next(&mut self) -> Option<Self::Item> {
        while self.next < self.end {
            let index = FileRowIndex::new(self.next);
            self.next += 1;
            let record = match self.record_at(index) {
                Ok(record) => record,
                Err(error) => return Some(Err(error)),
            };
            if let Some(acquisition_id) = &self.acquisition_id {
                match record.run_info().map_err(TableAccessError::from) {
                    Ok(record_acquisition_id) if record_acquisition_id == acquisition_id => {}
                    Ok(_) => continue,
                    Err(error) => return Some(Err(error)),
                }
            }
            return Some(Ok(record));
        }
        None
    }
}

impl<M: ConcurrencyMode> ReadTableIterContract<M> for ReadTableIter<M> {}
