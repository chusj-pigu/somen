//! todo: table module doc

// standard
use std::{
    error::Error,
    fmt::{
        self,
        Display,
        Formatter,
        Debug
    },
};
// third party

// local
use crate::{
    file::schema::SchemaError,
    io::{
        ipc_reader::IPCReaderError,
        reader::{ConcurrencyMode, RefCounted}
    },
    record::{
        batch::internal::BatchColumns,
        Record
    }
};
use crate::io::mmap::ByteRange;
use crate::{
    record::batch::{BatchError, BatchIndex, BatchResult},
    record::ReadError,
    file::FileRowIndex,
};

mod run_info;
mod read;
mod signal;

pub use self::{
    run_info::RunInfoTable,
    read::ReadTable,
    signal::SignalTable,
};

pub(crate) mod internal {
    pub use self::super::{
        read::ReadTableContract,
        run_info::RunInfoTableContract,
        signal::SignalTableContract,
    };
}

#[cfg(feature = "backend")]
pub mod backend {
    pub use super::internal::*;
}


#[derive(Debug)]
/// Errors encountered while accessing batch data.
pub enum TableError {
    /// todo
    SchemaError(SchemaError),

    /// The reader failed to decode the batch.
    DecodingFailure(IPCReaderError),
}

/// Errors returned while constructing or iterating table records.
#[derive(Debug)]
pub enum TableAccessError {
    /// Decoding or schema validation failed while loading a batch.
    Batch(BatchError),

    /// The requested row does not have a corresponding record batch.
    RowOutOfBounds(FileRowIndex),

    /// The reader context that owns the table has already been dropped.
    ContextUnavailable,

    /// An internal reference conversion contradicted a successfully decoded batch.
    ReferenceConstruction,

    /// A read record could not be inspected or converted while iterating.
    Read(ReadError),
}

impl Display for TableAccessError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Batch(error) => Display::fmt(error, f),
            Self::RowOutOfBounds(index) => write!(f, "row index {} out of bounds", index.value()),
            Self::ContextUnavailable => f.write_str("POD5 reader context is unavailable"),
            Self::ReferenceConstruction => f.write_str("unable to construct a record batch reference"),
            Self::Read(error) => Display::fmt(error, f),
        }
    }
}

impl Error for TableAccessError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Batch(error) => Some(error),
            Self::Read(error) => Some(error),
            Self::RowOutOfBounds(_) | Self::ContextUnavailable | Self::ReferenceConstruction => None,
        }
    }
}

impl From<BatchError> for TableAccessError {
    fn from(error: BatchError) -> Self {
        Self::Batch(error)
    }
}

impl From<ReadError> for TableAccessError {
    fn from(error: ReadError) -> Self {
        Self::Read(error)
    }
}

impl Display for TableError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::SchemaError(_) => write!(f, "Schema error"),
            Self::DecodingFailure(_) => write!(f, "Decoding error"),
        }
    }
}

impl Error for TableError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::SchemaError(e) => Some(e),
            Self::DecodingFailure(e) => Some(e),
        }
    }
}

impl From<IPCReaderError> for TableError {
    fn from(error: IPCReaderError) -> Self {
        TableError::DecodingFailure(error)
    }
}

impl From<SchemaError> for TableError {
    fn from(error: SchemaError) -> Self {
        TableError::SchemaError(error)
    }
}

pub(crate) trait BatchProvider<M: ConcurrencyMode, C: BatchColumns> {
    fn num_batches(&self) -> usize;
    fn get_batch(&self, batch_index: BatchIndex) -> BatchResult<M, C>;
    fn get_batch_byte_range(&self, batch_index: BatchIndex) -> ByteRange;
}
