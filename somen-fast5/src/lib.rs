//! FAST5, Oxford Nanopore's legacy HDF5-based signal format (read-only).
//!
//! ONT has retired FAST5: MinKNOW stopped writing it in 25.09 and Dorado 1.0
//! stopped reading it. Existing archives remain, so somen reads FAST5 to
//! convert it to POD5, but does not write it.
//!
//! # Status
//!
//! Scaffold. [`layout`] records where FAST5 keeps signal and metadata. The
//! HDF5 backend is chosen by the somen-ikx.9 spike; see
//! `docs/adr/0002-raw-format-crates.md` and `docs/research/raw-formats.md`.
//!
//! # Signal compression
//!
//! FAST5 signal datasets are chunked HDF5 datasets compressed either with
//! gzip (HDF5 filter 1, older files) or VBZ (registered HDF5 filter 32020,
//! the MinKNOW default since 2019). Each VBZ chunk is a 4-byte size header
//! followed by the same VBZ stream POD5 uses, so the reader decodes it with
//! somen's own VBZ decoder instead of the ONT HDF5 plugin.

pub mod layout;

pub use layout::Layout;
