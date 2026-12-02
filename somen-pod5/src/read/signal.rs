//! Whole-read signal assembly (somen-vh9).

use std::{
    error::Error as StdError,
    fmt::{self, Display, Formatter},
};

use crate::{
    file::{FileRowIndex, table::TableAccessError},
    io::reader::{ConcurrencyMode, Pod5Context, ReferenceModel},
    record::{
        ReadError, ReadRecord, SignalError, SignalRecord, batch::columns::SignalColumns,
        iter::BatchCursor,
    },
};

/// An error raised while assembling a read's signal.
#[derive(Debug)]
pub enum ReadSignalError {
    /// A read field (such as its signal row list) could not be read.
    Read(ReadError),
    /// A signal-table batch could not be loaded.
    Access(TableAccessError),
    /// A signal row could not be decoded.
    Signal(SignalError),
}

impl Display for ReadSignalError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(_) => f.write_str("cannot read signal row list"),
            Self::Access(_) => f.write_str("cannot load signal batch"),
            Self::Signal(_) => f.write_str("cannot decode signal row"),
        }
    }
}

impl StdError for ReadSignalError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Read(error) => Some(error),
            Self::Access(error) => Some(error),
            Self::Signal(error) => Some(error),
        }
    }
}

impl From<ReadSignalError> for std::io::Error {
    fn from(error: ReadSignalError) -> Self {
        std::io::Error::new(std::io::ErrorKind::InvalidData, error)
    }
}

impl<R: ReferenceModel> ReadRecord<R> {
    /// Decodes the read's full signal into `buf`, replacing its contents.
    ///
    /// Signal chunks are joined in order. Returns the number of samples.
    /// Reusing `buf` across reads avoids one allocation per read, like
    /// noodles `read_record`.
    pub fn read_signal(&self, buf: &mut Vec<i16>) -> Result<usize, ReadSignalError> {
        buf.clear();
        let rows = self.signal_row_indexes().map_err(ReadSignalError::Read)?;
        let context: &Pod5Context<R::ConcurrencyMode> = self.pod5_context();
        let registry = context.batch_registry();
        let lookup = registry.signal_lookup();
        let mut cursor = BatchCursor::new();
        for &row in rows {
            let (source, row) = cursor
                .locate(&lookup, FileRowIndex::new(row), |batch| {
                    registry.load_signal_batch(batch)
                })
                .map_err(ReadSignalError::Access)?;
            let record = SignalRecord::<
                <R::ConcurrencyMode as ConcurrencyMode>::InitialReferenceModel<SignalColumns>,
            >::new(source, row);
            buf.extend_from_slice(record.signal().map_err(ReadSignalError::Signal)?);
        }
        Ok(buf.len())
    }

    /// Returns the read's full signal as raw ADC values.
    pub fn signal(&self) -> Result<Vec<i16>, ReadSignalError> {
        let mut buf = Vec::new();
        self.read_signal(&mut buf)?;
        Ok(buf)
    }

    /// Decodes the read's signal into `buf` in picoamps, replacing its contents.
    ///
    /// Uses the read's calibration: `(adc + calibration_offset) * calibration_scale`,
    /// as the reference pod5 library does.
    pub fn read_signal_pa(
        &self,
        raw: &mut Vec<i16>,
        buf: &mut Vec<f32>,
    ) -> Result<usize, ReadSignalError> {
        self.read_signal(raw)?;
        let offset = self.calibration_offset().map_err(ReadSignalError::Read)?;
        let scale = self.calibration_scale().map_err(ReadSignalError::Read)?;
        buf.clear();
        buf.extend(raw.iter().map(|&adc| (f32::from(adc) + offset) * scale));
        Ok(buf.len())
    }

    /// Visits the read's signal chunks without decoding them, in order.
    ///
    /// Used by the writer to copy compressed signal unchanged.
    pub(crate) fn for_each_raw_chunk(
        &self,
        mut visit: impl FnMut(crate::record::types::LargeData<'_>, u32),
    ) -> Result<(), ReadSignalError> {
        let rows = self.signal_row_indexes().map_err(ReadSignalError::Read)?;
        let context: &Pod5Context<R::ConcurrencyMode> = self.pod5_context();
        let registry = context.batch_registry();
        let lookup = registry.signal_lookup();
        let mut cursor = BatchCursor::new();
        for &row in rows {
            let (source, row) = cursor
                .locate(&lookup, FileRowIndex::new(row), |batch| {
                    registry.load_signal_batch(batch)
                })
                .map_err(ReadSignalError::Access)?;
            let record = SignalRecord::<
                <R::ConcurrencyMode as ConcurrencyMode>::InitialReferenceModel<SignalColumns>,
            >::new(source, row);
            let samples = record.samples().map_err(ReadSignalError::Signal)?;
            visit(
                record.raw_signal().map_err(ReadSignalError::Signal)?,
                samples,
            );
        }
        Ok(())
    }
}
