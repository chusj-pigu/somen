// standard
// third party

// local
use crate::{io::reader::ReferenceModel, record::batch::internal::BatchColumns};

mod buffer;
mod read;
mod run_info;
mod signal;
pub mod types;

pub use self::{
    buffer::SignalBuffer,
    read::{ReadColumnError, ReadError, ReadRecord},
    run_info::{RunInfoColumnError, RunInfoError, RunInfoRecord},
    signal::{SignalColumnError, SignalData, SignalError, SignalRecord},
};

pub(crate) mod internal {
    pub mod contracts {
        pub use self::super::super::{
            buffer::SignalBufferContract, read::ReadRecordContract,
            run_info::RunInfoRecordContract, signal::SignalRecordContract,
        };
    }
}

#[cfg(feature = "backend")]
pub use self::internal::contracts;

/// A `Record` provides access to a specific row in a [`Batch`](crate::record::batch)
/// and describes how it can be turned into an owned variant which can live longer and
/// has additional properties.
///
///

/// A `Record` can  
pub trait Record<R: ReferenceModel> {
    /// The type of [`Batch`] the record references.
    type BatchColumns: BatchColumns;

    /// The longer lived version of the [`BatchAccess`] pointer of the record.
    type StoredRecord: Record<R::StoredReferenceModel<Self::BatchColumns>>;

    /// Converts a record from local access to a longer-lived owned version.
    fn to_stored(self) -> Self::StoredRecord;
}
