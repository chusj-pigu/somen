//! [`somen_core::read::Record`] for SLOW5/BLOW5 records.
//!
//! Field mapping follows `docs/research/raw-formats.md`: aux fields carry
//! POD5's per-read fields under the same names (`start_time` for
//! `start_sample`, `start_mux` for `well`), the read group gives the run id,
//! and calibration comes from `offset`, `range` and `digitisation`.

use std::io;

use somen_core::{Calibration, ReadId, read::Record as CoreRecord};

use crate::record::Record;

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

impl Record {
    fn aux_f32(&self, name: &str) -> Option<f32> {
        self.aux(name)?.as_f64().map(|v| v as f32)
    }
}

impl CoreRecord for Record {
    fn read_id(&self) -> io::Result<ReadId> {
        self.read_id()
            .parse()
            .map_err(|e| invalid(format!("{e} (POD5 and this API need UUID read ids)")))
    }

    fn read_number(&self) -> io::Result<Option<u32>> {
        Ok(self.read_number())
    }

    fn channel(&self) -> io::Result<Option<u16>> {
        Ok(self.channel())
    }

    fn well(&self) -> io::Result<Option<u8>> {
        Ok(self.well())
    }

    fn pore_type(&self) -> io::Result<Option<&str>> {
        Ok(self
            .aux("pore_type")
            .and_then(|value| value.as_str())
            .or_else(|| self.group()?.get("pore_type")))
    }

    fn start_sample(&self) -> io::Result<Option<u64>> {
        Ok(self.start_sample())
    }

    fn num_samples(&self) -> io::Result<u64> {
        Ok(self.num_samples()? as u64)
    }

    fn end_reason(&self) -> io::Result<Option<&str>> {
        Ok(self.end_reason())
    }

    fn end_reason_forced(&self) -> io::Result<Option<bool>> {
        Ok(None)
    }

    fn run_id(&self) -> io::Result<Option<&str>> {
        Ok(self.group().and_then(|group| group.run_id()))
    }

    fn calibration_offset(&self) -> io::Result<f32> {
        Ok(self.offset() as f32)
    }

    fn calibration_scale(&self) -> io::Result<f32> {
        Ok(self.calibration_scale() as f32)
    }

    fn calibration(&self) -> io::Result<Calibration> {
        Ok(Record::calibration(self))
    }

    fn median_before(&self) -> io::Result<Option<f32>> {
        Ok(self.median_before().map(|v| v as f32))
    }

    fn open_pore_level(&self) -> io::Result<Option<f32>> {
        Ok(self.aux_f32("open_pore_level"))
    }

    fn tracked_scaling_scale(&self) -> io::Result<Option<f32>> {
        Ok(self.aux_f32("tracked_scaling_scale"))
    }

    fn tracked_scaling_shift(&self) -> io::Result<Option<f32>> {
        Ok(self.aux_f32("tracked_scaling_shift"))
    }

    fn predicted_scaling_scale(&self) -> io::Result<Option<f32>> {
        Ok(self.aux_f32("predicted_scaling_scale"))
    }

    fn predicted_scaling_shift(&self) -> io::Result<Option<f32>> {
        Ok(self.aux_f32("predicted_scaling_shift"))
    }

    fn num_reads_since_mux_change(&self) -> io::Result<Option<u32>> {
        Ok(self.num_reads_since_mux_change())
    }

    fn time_since_mux_change(&self) -> io::Result<Option<f32>> {
        Ok(self.aux_f32("time_since_mux_change"))
    }

    fn num_minknow_events(&self) -> io::Result<Option<u64>> {
        Ok(self.num_minknow_events())
    }

    fn read_signal(&self, buf: &mut Vec<i16>) -> io::Result<()> {
        buf.clear();
        Ok(Record::read_signal(self, buf)?)
    }
}
