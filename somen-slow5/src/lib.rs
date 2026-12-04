//! SLOW5 and BLOW5 nanopore signal formats.
//!
//! SLOW5 is a tab-separated text format for raw nanopore signal; BLOW5 is its
//! binary equivalent, in the way BAM relates to SAM. Both hold a header (one
//! column of attributes per read group) followed by one record per read.
//! BLOW5 compresses each record (zlib or zstd) and, separately, the signal
//! inside it (svb-zd or ex-zd).
//!
//! # Status
//!
//! Reads SLOW5 and BLOW5 (every record and signal compression slow5lib
//! writes: none, zlib or zstd records; none, svb-zd or ex-zd signal).
//! Reads and writes the slow5tools `.idx` index and queries records by read
//! id ([`index`], [`Reader::query`]). Writes BLOW5 with every compression
//! pair ([`io::writer`]), including metadata edits through [`RecordBuf`].
//! Writing SLOW5 text is not supported. See `docs/research/raw-formats.md` for the format notes
//! and `docs/adr/0002-raw-format-crates.md` for the plan.
//!
//! ```no_run
//! use somen_slow5::io::reader::Builder;
//!
//! let mut reader = Builder.build_from_path("reads.blow5")?;
//! for result in reader.records() {
//!     let record = result?;
//!     println!("{}\t{}", record.read_id(), record.num_samples()?);
//! }
//! # Ok::<_, Box<dyn std::error::Error>>(())
//! ```
//!
//! # References
//!
//! - Specification: <https://hasindu2008.github.io/slow5specs> (PDF only).
//! - Reference implementation: hasindu2008/slow5lib (C). Where the PDF and
//!   slow5lib disagree, slow5lib is authoritative.

pub mod aux;
pub mod codec;
mod core;
pub mod header;
pub mod index;
pub mod io;
pub mod record;

pub use aux::{AuxField, AuxType, AuxValue};
pub use header::{
    Header, HeaderError, Prefix, ReadGroup, RecordCompression, SignalCompression, Version,
};
pub use index::{Index, IndexError};
pub use io::{ReadError, Reader, WriteError, Writer};
pub use record::{Record, RecordBuf, RecordError};
