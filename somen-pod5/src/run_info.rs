//! POD5 run-info records.
//!
//! One run-info record describes an acquisition (flow cell, sample, protocol,
//! sample rate). Reads refer to it by acquisition id, like SAM read groups.

use crate::{
    io::reader::{ConcurrencyMode, Local},
    record::batch::columns::RunInfoColumns,
};

/// A lazily decoded, zero-copy run-info record.
///
/// `M` is the reader's concurrency mode. It defaults to the single-threaded
/// [`Local`] mode.
pub type Record<M = Local> =
    crate::record::RunInfoRecord<<M as ConcurrencyMode>::InitialReferenceModel<RunInfoColumns>>;

/// Iterator over records, returned by the [`Reader`](crate::Reader).
pub type Records<M = Local> = crate::record::iter::RunInfoTableIter<M>;

pub use crate::record::{RunInfoColumnError as ColumnError, RunInfoError as Error};
