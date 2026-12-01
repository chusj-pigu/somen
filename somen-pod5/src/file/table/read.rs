// standard
use std::sync::OnceLock;

// third party
// local
use crate::{
    io::{
        reader::{
            RefCounted,
            ConcurrencyMode,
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
                ReadColumns,
            },
        },
        iter::{ReadIterContract, ReadIter},
        Record
    },
    file::{
        schema::{ColumnSchema, ReadSchema},
        table::TableError,
        FileRowIndex,
        Pod5,
    }
};
use std::sync::Arc;
use crate::file::table::BatchProvider;
use crate::io::mmap::ByteRange;
use crate::record::ReadRecord;

/// todo
pub trait ReadTableContract<M: ConcurrencyMode> {
    /// todo
    type Iter: ReadIterContract<M>;

    /// todo
    type Record: Record<M::InitialReferenceModel<ReadColumns>, BatchColumns = ReadColumns>;

    /// todo
    fn iter(&self) -> Self::Iter;

    /// todo
    fn record(&self, index: FileRowIndex) -> Self::Record;

    /// todo
    fn find_batch(&self, row_index: FileRowIndex) -> BatchResult<M, ReadColumns>;

    /// todo
    fn get_batch(&self, batch_index: BatchIndex) -> BatchResult<M, ReadColumns>;
}

/// todo
pub struct ReadTable<M: ConcurrencyMode> {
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

impl<M: ConcurrencyMode> ReadTable<M> {
    /// Opens the embedded IPC table located at `table_range` within `mmap`.
    pub(crate) fn new(
        mmap: Arc<Mmap>,
        table_range: ByteRange,
    ) -> Result<(Self, Metadata), TableError> {
        let buffer = Mmap::table_buffer(&mmap, table_range);
        let (ipc_reader,schema,  metadata) = IPCReader::new(buffer)?;
        ReadSchema::validate_schema(schema)?;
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
            panic!("read table context initialized more than once");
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

impl<M: ConcurrencyMode> BatchProvider<M, ReadColumns> for ReadTable<M> {
    fn num_batches(&self) -> usize { self.ipc_reader.num_batches() }
    fn get_batch(&self, batch_index: BatchIndex) -> BatchResult<M, ReadColumns> {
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

impl<M: ConcurrencyMode> ReadTableContract<M> for ReadTable<M> {
    type Iter = ReadIter<M>;
    type Record = ReadRecord<M::InitialReferenceModel<ReadColumns>>;

    fn iter(&self) -> Self::Iter {
        todo!()
    }

    fn record(&self, index: FileRowIndex) -> Self::Record {
        todo!()
    }

    fn find_batch(&self, row_index: FileRowIndex) -> BatchResult<M, ReadColumns> {
        let index = match self.batch_index_lookup.search(row_index) {
            Some(index) => index,
            None => return Err(BatchError::OutOfBounds(row_index, TableName::Read ))
        };
        <Self as ReadTableContract<M>>::get_batch(self, index)
    }

    fn get_batch(&self, batch_index: BatchIndex) -> BatchResult<M, ReadColumns> {
        if usize::from(batch_index) >= self.ipc_reader.num_batches() {
            return <Self as BatchProvider<M, ReadColumns>>::get_batch(self, batch_index);
        }
        self.mmap.will_need(self.file_batch_range(batch_index));
        <Self as BatchProvider<M, ReadColumns>>::get_batch(self, batch_index)
    }
}
