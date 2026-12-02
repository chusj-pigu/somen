//! POD5 signal-table rows.
//!
//! A signal row is one chunk of a read's raw samples. VBZ rows are decoded on
//! first access.

use crate::{
    io::reader::{ConcurrencyMode, Local},
    record::batch::columns::SignalColumns,
};

/// A lazily decoded, zero-copy signal record.
///
/// `M` is the reader's concurrency mode. It defaults to the single-threaded
/// [`Local`] mode.
pub type Record<M = Local> =
    crate::record::SignalRecord<<M as ConcurrencyMode>::InitialReferenceModel<SignalColumns>>;

/// Iterator over records, returned by the [`Reader`](crate::Reader).
pub type Records<M = Local> = crate::record::iter::SignalIter<M>;

pub use crate::record::{SignalColumnError as ColumnError, SignalError as Error};
