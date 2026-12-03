//! [`somen_core::read::Record`] for POD5 reads.

use std::io;

use somen_core::{ReadId, read::Record as CoreRecord};

use crate::{io::reader::ReferenceModel, record::ReadRecord};

impl<R: ReferenceModel> CoreRecord for ReadRecord<R> {
    fn read_id(&self) -> io::Result<ReadId> {
        Ok(ReadId(*ReadRecord::read_id(self)?.as_bytes()))
    }

    fn read_number(&self) -> io::Result<Option<u32>> {
        Ok(Some(ReadRecord::read_number(self)?))
    }

    fn channel(&self) -> io::Result<Option<u16>> {
        Ok(Some(ReadRecord::channel(self)?))
    }

    fn well(&self) -> io::Result<Option<u8>> {
        Ok(Some(ReadRecord::well(self)?))
    }

    fn pore_type(&self) -> io::Result<Option<&str>> {
        Ok(ReadRecord::pore_type(self)?)
    }

    fn start_sample(&self) -> io::Result<Option<u64>> {
        Ok(Some(ReadRecord::start(self)?))
    }

    fn num_samples(&self) -> io::Result<u64> {
        Ok(ReadRecord::num_samples(self)?)
    }

    fn end_reason(&self) -> io::Result<Option<&str>> {
        Ok(ReadRecord::end_reason(self)?)
    }

    fn end_reason_forced(&self) -> io::Result<Option<bool>> {
        Ok(ReadRecord::end_reason_forced(self)?)
    }

    fn run_id(&self) -> io::Result<Option<&str>> {
        Ok(Some(ReadRecord::run_info(self)?))
    }

    fn calibration_offset(&self) -> io::Result<f32> {
        Ok(ReadRecord::calibration_offset(self)?)
    }

    fn calibration_scale(&self) -> io::Result<f32> {
        Ok(ReadRecord::calibration_scale(self)?)
    }

    fn median_before(&self) -> io::Result<Option<f32>> {
        Ok(ReadRecord::median_before(self)?)
    }

    fn open_pore_level(&self) -> io::Result<Option<f32>> {
        Ok(ReadRecord::open_pore_level(self)?)
    }

    fn tracked_scaling_scale(&self) -> io::Result<Option<f32>> {
        Ok(ReadRecord::tracked_scaling_scale(self)?)
    }

    fn tracked_scaling_shift(&self) -> io::Result<Option<f32>> {
        Ok(ReadRecord::tracked_scaling_shift(self)?)
    }

    fn predicted_scaling_scale(&self) -> io::Result<Option<f32>> {
        Ok(ReadRecord::predicted_scaling_scale(self)?)
    }

    fn predicted_scaling_shift(&self) -> io::Result<Option<f32>> {
        Ok(ReadRecord::predicted_scaling_shift(self)?)
    }

    fn num_reads_since_mux_change(&self) -> io::Result<Option<u32>> {
        Ok(ReadRecord::num_reads_since_mux_change(self)?)
    }

    fn time_since_mux_change(&self) -> io::Result<Option<f32>> {
        Ok(ReadRecord::time_since_mux_change(self)?)
    }

    fn num_minknow_events(&self) -> io::Result<Option<u64>> {
        Ok(ReadRecord::num_minknow_events(self)?)
    }

    fn read_signal(&self, buf: &mut Vec<i16>) -> io::Result<()> {
        ReadRecord::read_signal(self, buf)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use somen_core::{EndReason, read::Record as CoreRecord};

    use crate::io::{reader::Builder, writer::END_REASONS};

    fn fixture() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/real-vbz.pod5")
    }

    /// Generic code sees the same values as the inherent accessors.
    fn summarize(record: &impl CoreRecord) -> (String, u64, Option<String>, Vec<i16>) {
        let mut signal = Vec::new();
        record.read_signal(&mut signal).unwrap();
        (
            record.read_id().unwrap().to_string(),
            record.num_samples().unwrap(),
            record.end_reason().unwrap().map(str::to_owned),
            signal,
        )
    }

    #[test]
    fn trait_matches_inherent_accessors() {
        let reader = Builder::default().build_from_path(fixture()).unwrap();
        let mut seen = 0;
        for result in reader.reads() {
            seen += 1;
            let record = result.unwrap();
            let (id, n, end_reason, signal) = summarize(&record);
            assert_eq!(id, record.read_id().unwrap().to_string());
            assert_eq!(n, signal.len() as u64);
            assert_eq!(signal, record.signal().unwrap());
            assert_eq!(end_reason.as_deref(), record.end_reason().unwrap());
            if let Some(label) = end_reason {
                assert!(EndReason::from_label(&label).is_some(), "{label}");
            }
        }
        assert!(seen > 0);
    }

    #[test]
    fn writer_end_reasons_match_core() {
        let core: Vec<&str> = EndReason::ALL.iter().map(|r| r.as_str()).collect();
        assert_eq!(END_REASONS, core.as_slice());
    }
}
