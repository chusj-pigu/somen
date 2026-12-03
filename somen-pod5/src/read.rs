//! POD5 read records.
//!
//! A read holds per-read metadata (channel, calibration, end reason, and so
//! on) and references its signal rows. This mirrors a noodles `Record`.

use crate::{
    io::reader::{ConcurrencyMode, Local},
    record::batch::columns::ReadColumns,
};

/// A lazily decoded, zero-copy read record.
///
/// `M` is the reader's concurrency mode. It defaults to the single-threaded
/// [`Local`] mode.
pub type Record<M = Local> =
    crate::record::ReadRecord<<M as ConcurrencyMode>::InitialReferenceModel<ReadColumns>>;

/// Iterator over records, returned by the [`Reader`](crate::Reader).
pub type Records<M = Local> = crate::record::iter::ReadTableIter<M>;

pub use crate::record::{ReadColumnError as ColumnError, ReadError as Error};

mod core;
mod index;
mod record_buf;
mod signal;

pub use self::{
    index::{Index, ParseReadIdError, Query, ReadId},
    record_buf::RecordBuf,
    signal::ReadSignalError,
};
