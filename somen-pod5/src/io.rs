//! POD5 I/O

pub(crate) mod decoder;
pub(crate) mod flatbuffer;
pub(crate) mod ipc_reader;
pub(crate) mod mmap;
pub mod reader;
pub(crate) mod vendor;
pub mod writer;

pub use self::{reader::Reader, writer::Writer};
