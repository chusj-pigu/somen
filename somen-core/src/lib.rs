//! Shared types for nanopore raw signal formats.
//!
//! somen reads several formats that store the same thing, digitised current
//! per read, in different containers:
//!
//! | Format | Container | Crate |
//! | --- | --- | --- |
//! | POD5 | Apache Arrow IPC tables with a flatbuffer footer | `somen-pod5` |
//! | SLOW5 / BLOW5 | Tab-separated text / its binary equivalent | `somen-slow5` |
//! | FAST5 | HDF5 (single-read and multi-read layouts) | `somen-fast5` |
//!
//! This crate holds what they share: [`Format`] detection from leading bytes,
//! [`Calibration`] for converting raw ADC values to picoamps, [`ReadId`],
//! [`EndReason`] labels, and the [`read::Record`] trait that every format's
//! record implements.

mod calibration;
mod end_reason;
mod format;
pub mod read;
mod read_id;

pub use calibration::Calibration;
pub use end_reason::{EndReason, ParseEndReasonError};
pub use format::{DetectError, Format};
pub use read_id::{ParseReadIdError, ReadId};
