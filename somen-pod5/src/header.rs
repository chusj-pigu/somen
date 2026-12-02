//! POD5 file header: footer metadata and run info.
//!
//! Like `sam::Header`, which carries read groups that records refer to, a
//! POD5 `Header` carries the run-info records that reads refer to by
//! acquisition id (ADR 0001 section 3).

use crate::run_info;

/// File-level metadata and the run-info records of a POD5 file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Header {
    file_identifier: String,
    software: String,
    pod5_version: String,
    run_infos: Vec<run_info::RecordBuf>,
}

impl Header {
    /// Creates a header from its parts.
    pub fn new(
        file_identifier: String,
        software: String,
        pod5_version: String,
        run_infos: Vec<run_info::RecordBuf>,
    ) -> Self {
        Self {
            file_identifier,
            software,
            pod5_version,
            run_infos,
        }
    }

    /// Returns the file identifier shared by the footer and every table.
    pub fn file_identifier(&self) -> &str {
        &self.file_identifier
    }

    /// Returns the software that wrote the file.
    pub fn software(&self) -> &str {
        &self.software
    }

    /// Returns the POD5 specification version the file declares.
    pub fn pod5_version(&self) -> &str {
        &self.pod5_version
    }

    /// Returns the run-info records, in file order.
    pub fn run_infos(&self) -> &[run_info::RecordBuf] {
        &self.run_infos
    }

    /// Returns a mutable reference to the run-info records.
    pub fn run_infos_mut(&mut self) -> &mut Vec<run_info::RecordBuf> {
        &mut self.run_infos
    }

    /// Returns the run info with the given acquisition id, if any.
    ///
    /// Reads refer to their run info through
    /// [`read::Record::run_info`](crate::read::Record).
    pub fn run_info(&self, acquisition_id: &str) -> Option<&run_info::RecordBuf> {
        self.run_infos
            .iter()
            .find(|run_info| run_info.acquisition_id == acquisition_id)
    }
}
