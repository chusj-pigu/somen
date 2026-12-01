// standard
use std::sync::OnceLock;

// third party
// local
use crate::{
    io::{
        reader::{
            BatchRefOf,
            RefCounted,
            ConcurrencyMode,
            InitialBatchRef,
            Pod5Context,
            WeakRefCounted,
        },
        ipc_reader::{
            IPCReader,
            Metadata,
        },
        mmap::Mmap,
    },
    record::{
        batch::{
            BatchCore,
            BatchError,
            BatchIndex,
            BatchIndexLookup,
            BatchResult,
            TableName,
            columns::{
                BatchColumns,
                SignalColumns,
            },
        },
        iter::{SignalIter, SignalIterContract},
        Record
    },
    file::{
        schema::{ColumnSchema, SignalSchema},
        table::{TableAccessError, TableError},
        FileRowIndex,
        Pod5,
    }
};
use std::sync::Arc;
use crate::file::table::BatchProvider;
use crate::io::mmap::ByteRange;
use crate::record::internal::contracts::SignalRecordContract;
use crate::record::SignalRecord;

/// todo
pub trait SignalTableContract<M: ConcurrencyMode> {
    /// todo
    type Iter: SignalIterContract<M>;

    /// todo
    type Record: SignalRecordContract<M::InitialReferenceModel<SignalColumns>>;

    /// todo
    fn iter(&self) -> Result<Self::Iter, TableAccessError>;

    /// todo
    fn record(&self, index: FileRowIndex) -> Result<Self::Record, TableAccessError>;

    /// todo
    fn find_batch(&self, row_index: FileRowIndex) -> BatchResult<M, SignalColumns>;

    /// todo
    fn get_batch(&self, batch_index: BatchIndex) -> BatchResult<M, SignalColumns>;
}

/// todo
pub struct SignalTable<M: ConcurrencyMode> {
    /// todo
    ipc_reader: IPCReader,

    /// todo
    batch_index_lookup: M::RefCounted<BatchIndexLookup>,

    /// The shared memory map backing every table of the file.
    mmap: Arc<Mmap>,

    /// The file-absolute byte offset at which this table's IPC file starts.
    table_offset: usize,

    /// Weak access to the reader-owned context used by public record APIs.
    context: OnceLock<M::WeakRefCounted<Pod5Context<M>>>,
}

impl<M: ConcurrencyMode> SignalTable<M> {
    /// Opens the embedded IPC table located at `table_range` within `mmap`.
    pub(crate) fn new(
        mmap: Arc<Mmap>,
        table_range: ByteRange,
    ) -> Result<(Self, Metadata), TableError> {
        let buffer = Mmap::table_buffer(&mmap, table_range);
        let (ipc_reader,schema,  metadata) = IPCReader::new(buffer)?;
        SignalSchema::validate_schema(schema)?;
        let batch_index_lookup = ipc_reader.get_batch_index_lookup()?;
        Ok((
            Self {
                ipc_reader,
                batch_index_lookup: M::RefCounted::new(batch_index_lookup),
                mmap,
                table_offset: table_range.start(),
                context: OnceLock::new(),
            },
            metadata
        ))
    }

    pub(crate) fn get_ipc_reader(&self) -> &IPCReader {
        &self.ipc_reader
    }

    pub(crate) fn set_context(&self, context: M::WeakRefCounted<Pod5Context<M>>) {
        if self.context.set(context).is_err() {
            panic!("signal table context initialized more than once");
        }
    }

    pub(crate) fn context(&self) -> Option<M::RefCounted<Pod5Context<M>>> {
        self.context.get()?.upgrade()
    }

    /// Returns the number of record batches in the table.
    pub fn num_batches(&self) -> usize {
        self.ipc_reader.num_batches()
    }

    /// Returns the total number of rows in the table.
    pub fn num_rows(&self) -> u64 {
        self.batch_index_lookup.total_rows()
    }

    /// Returns the file-absolute byte range of a batch.
    ///
    /// IPC block offsets are relative to the embedded table, while memory-map
    /// hints address the whole file.
    fn file_batch_range(&self, batch_index: BatchIndex) -> ByteRange {
        let range = self.ipc_reader.get_batch_range(batch_index);
        ByteRange::new(self.table_offset + range.start(), range.length())
    }
}

impl<M: ConcurrencyMode> BatchProvider<M, SignalColumns> for SignalTable<M> {
    fn num_batches(&self) -> usize { self.ipc_reader.num_batches() }
    fn get_batch(&self, batch_index: BatchIndex) -> BatchResult<M, SignalColumns> {
        let batch = match self.ipc_reader.get_batch(batch_index) {
            Ok(batch) => batch,
            Err(e) => return Err(e.into()),
        };
        BatchCore::new(batch, self.file_batch_range(batch_index), self.mmap.clone())
    }

    fn get_batch_byte_range(&self, batch_index: BatchIndex) -> ByteRange {
        self.file_batch_range(batch_index)
    }
}

impl<M: ConcurrencyMode> SignalTableContract<M> for SignalTable<M> {
    type Iter = SignalIter<M>;
    type Record = SignalRecord<M::InitialReferenceModel<SignalColumns>>;

    fn iter(&self) -> Result<Self::Iter, TableAccessError> {
        let context = self.context().ok_or(TableAccessError::ContextUnavailable)?;
        Ok(SignalIter::new(context, self.batch_index_lookup.clone()))
    }

    fn record(&self, index: FileRowIndex) -> Result<Self::Record, TableAccessError> {
        let batch_index = self
            .batch_index_lookup
            .search(index)
            .ok_or(TableAccessError::RowOutOfBounds(index))?;
        let (batch_start, _) = self
            .batch_index_lookup
            .get(batch_index)
            .ok_or(TableAccessError::RowOutOfBounds(index))?;
        let row = index
            .local(batch_start)
            .ok_or(TableAccessError::RowOutOfBounds(index))?;
        let batch = <Self as SignalTableContract<M>>::get_batch(self, batch_index)
            .map_err(TableAccessError::from)?;
        let shared = <BatchRefOf<M, SignalColumns> as InitialBatchRef<SignalColumns>>::share(Ok(batch));
        let source = <BatchRefOf<M, SignalColumns> as InitialBatchRef<SignalColumns>>::from_shared(shared)
            .map_err(|_| TableAccessError::ReferenceConstruction)?;
        Ok(SignalRecord::new(source, row))
    }

    fn find_batch(&self, row_index: FileRowIndex) -> BatchResult<M, SignalColumns> {
        let index = match self.batch_index_lookup.search(row_index) {
            Some(index) => index,
            None => return Err(BatchError::OutOfBounds(row_index, TableName::Signal ))
        };
        <Self as SignalTableContract<M>>::get_batch(self, index)
    }

    fn get_batch(&self, batch_index: BatchIndex) -> BatchResult<M, SignalColumns> {
        if usize::from(batch_index) >= self.ipc_reader.num_batches() {
            return <Self as BatchProvider<M, SignalColumns>>::get_batch(self, batch_index);
        }
        self.mmap.will_need(self.file_batch_range(batch_index));
        <Self as BatchProvider<M, SignalColumns>>::get_batch(self, batch_index)
    }
}
