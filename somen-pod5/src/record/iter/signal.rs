use crate::{
    file::{BatchRowIndex, FileRowIndex, table::TableAccessError},
    io::reader::{BatchRefOf, ConcurrencyMode, Pod5Context},
    record::{
        SignalBuffer, SignalRecord,
        batch::{BatchIndexLookup, columns::SignalColumns},
        internal::contracts::ReadRecordContract,
        iter::ReadTableIter,
    },
};

pub trait SignalBufferIterContract<M: ConcurrencyMode> {}

/// Iterates the [`SignalRecord`]s of a `SignalBatch`, in row order.
pub struct SignalBufferIter<M: ConcurrencyMode> {
    batch_ref: BatchRefOf<M, SignalColumns>,
    cursor: u32,
    len: u32,
}

impl<M: ConcurrencyMode> SignalBufferIter<M> {
    pub(crate) fn new(batch_ref: BatchRefOf<M, SignalColumns>) -> Self {
        let len = u32::try_from(batch_ref.as_record_batch().num_rows()).unwrap_or(u32::MAX);
        Self {
            batch_ref,
            cursor: 0,
            len,
        }
    }
}

impl<M: ConcurrencyMode> Iterator for SignalBufferIter<M> {
    type Item = SignalRecord<M::InitialReferenceModel<SignalColumns>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.cursor >= self.len {
            return None;
        }
        let row = BatchRowIndex::new(self.cursor);
        self.cursor += 1;
        Some(SignalRecord::new(self.batch_ref.clone(), row))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = (self.len - self.cursor) as usize;
        (remaining, Some(remaining))
    }
}

impl<M: ConcurrencyMode> SignalBufferIterContract<M> for SignalBufferIter<M> {}

/// An iterator over signal-table rows.
pub trait SignalIterContract<M: ConcurrencyMode>:
    Iterator<Item = Result<SignalRecord<M::InitialReferenceModel<SignalColumns>>, TableAccessError>>
{
}

/// Iterates individual signal-table rows in file-row order.
pub struct SignalIter<M: ConcurrencyMode> {
    cursor: crate::record::iter::BatchCursor<M, SignalColumns>,
    context: M::RefCounted<Pod5Context<M>>,
    lookup: M::RefCounted<BatchIndexLookup>,
    next: u64,
    end: u64,
}

impl<M: ConcurrencyMode> SignalIter<M> {
    pub(crate) fn new(
        context: M::RefCounted<Pod5Context<M>>,
        lookup: M::RefCounted<BatchIndexLookup>,
    ) -> Self {
        Self {
            end: lookup.total_rows(),
            context,
            lookup,
            next: 0,
            cursor: crate::record::iter::BatchCursor::new(),
        }
    }

    fn record_at(
        &mut self,
        index: FileRowIndex,
    ) -> Result<SignalRecord<M::InitialReferenceModel<SignalColumns>>, TableAccessError> {
        let context_ref = &self.context;
        let (source, row) = self.cursor.locate(&self.lookup, index, |batch_index| {
            context_ref.batch_registry().load_signal_batch(batch_index)
        })?;
        Ok(SignalRecord::new(source, row))
    }
}

impl<M: ConcurrencyMode> Iterator for SignalIter<M> {
    type Item = Result<SignalRecord<M::InitialReferenceModel<SignalColumns>>, TableAccessError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next == self.end {
            return None;
        }
        let index = FileRowIndex::new(self.next);
        self.next += 1;
        Some(self.record_at(index))
    }
}

impl<M: ConcurrencyMode> SignalIterContract<M> for SignalIter<M> {}

/// An iterator that resolves the read-level signal buffers for a read iterator.
pub trait ReadSignalBufferIterContract<M: ConcurrencyMode>:
    Iterator<Item = Result<SignalBuffer<M::InitialReferenceModel<SignalColumns>>, TableAccessError>>
{
}

/// Converts read records into their read-level signal buffers.
pub struct ReadSignalBufferIter<M: ConcurrencyMode> {
    reads: ReadTableIter<M>,
}

impl<M: ConcurrencyMode> ReadSignalBufferIter<M> {
    pub(crate) fn new(reads: ReadTableIter<M>) -> Self {
        Self { reads }
    }
}

impl<M: ConcurrencyMode> Iterator for ReadSignalBufferIter<M> {
    type Item = Result<SignalBuffer<M::InitialReferenceModel<SignalColumns>>, TableAccessError>;

    fn next(&mut self) -> Option<Self::Item> {
        self.reads.next().map(|record| {
            let record = record?;
            record.signals().map_err(TableAccessError::from)
        })
    }
}

impl<M: ConcurrencyMode> ReadSignalBufferIterContract<M> for ReadSignalBufferIter<M> {}
