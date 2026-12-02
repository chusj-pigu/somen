//! **somen-pod5** handles the reading and writing of the POD5 format.
//!
//! POD5 is a format used to store raw electrical signal data from DNA and RNA sequencing.
//! Developed by *Oxford Nanopore Technologies*, it is produced by their devices
//! such as *MinION*, *GridION* and *PromethION*.
//!
//! A POD5 file contains three categories of data: run information, reads, and
//! signal samples. Signal samples are exposed as buffers associated with each read, while run
//! information and reads are exposed as individual records.

extern crate core;

#[cfg(not(any(unix, windows)))]
compile_error!("This crate only supports Windows and Unix-based operating systems.");
pub mod file;
mod header;
pub mod io;
pub mod read;
pub mod record;
pub mod run_info;
pub mod signal;

pub use self::{header::Header, io::Reader};

/// Converts public error types into `std::io::Error` with kind `InvalidData`,
/// so `?` works in functions returning `io::Result` (ADR 0001 section 6).
macro_rules! into_io_error {
    ($($ty:ty),+ $(,)?) => {$(
        impl From<$ty> for std::io::Error {
            fn from(error: $ty) -> Self {
                std::io::Error::new(std::io::ErrorKind::InvalidData, error)
            }
        }
    )+};
}

into_io_error!(
    file::table::TableAccessError,
    record::ReadError,
    record::RunInfoError,
    record::SignalError,
    record::batch::BatchError,
);
