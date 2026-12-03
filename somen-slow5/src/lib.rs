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
//! Scaffold. [`header::Prefix`] parses the fixed BLOW5 header prefix and the
//! first lines of a SLOW5 header, enough to identify a file and its
//! compression. Records, the `.idx` index and writing are tracked under the
//! somen-ikx epic. See `docs/research/raw-formats.md` for the format notes
//! and `docs/adr/0002-raw-format-crates.md` for the plan.
//!
//! # References
//!
//! - Specification: <https://hasindu2008.github.io/slow5specs> (PDF only).
//! - Reference implementation: hasindu2008/slow5lib (C). Where the PDF and
//!   slow5lib disagree, slow5lib is authoritative.

pub mod header;

pub use header::{HeaderError, Prefix, RecordCompression, SignalCompression, Version};
