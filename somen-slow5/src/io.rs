//! I/O: reading SLOW5 and BLOW5 files, writing BLOW5.

pub mod reader;
pub mod writer;

pub use reader::{Query, ReadError, Reader};
pub use writer::{WriteError, Writer};
