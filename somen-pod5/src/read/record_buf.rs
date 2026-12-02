//! Owned read metadata, like a noodles `RecordBuf` (ADR 0001 section 8a).

use crate::{
    io::reader::ReferenceModel,
    record::{ReadError, ReadRecord},
};

use super::ReadId;

/// Owned, editable read metadata.
///
/// Holds every read-table field except the signal itself. Signal is passed
/// to the writer separately, so editing metadata never decodes or re-encodes
/// it. `num_samples` and the signal row list are derived by the writer.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordBuf {
    /// Read id.
    pub read_id: ReadId,
    /// Read number within the channel.
    pub read_number: u32,
    /// First sample of the read, counted from the start of acquisition.
    pub start: u64,
    /// Channel.
    pub channel: u16,
    /// Well.
    pub well: u8,
    /// Pore type.
    pub pore_type: Option<String>,
    /// ADC to pA offset.
    pub calibration_offset: f32,
    /// ADC to pA scale.
    pub calibration_scale: f32,
    /// Median current before the read.
    pub median_before: Option<f32>,
    /// Why the read ended.
    pub end_reason: Option<String>,
    /// Whether the end reason was forced.
    pub end_reason_forced: Option<bool>,
    /// Acquisition id of the run info this read belongs to.
    pub run_info: String,
    /// Number of MinKNOW events.
    pub num_minknow_events: Option<u64>,
    /// Tracked scaling scale.
    pub tracked_scaling_scale: Option<f32>,
    /// Tracked scaling shift.
    pub tracked_scaling_shift: Option<f32>,
    /// Predicted scaling scale.
    pub predicted_scaling_scale: Option<f32>,
    /// Predicted scaling shift.
    pub predicted_scaling_shift: Option<f32>,
    /// Reads since the last mux change.
    pub num_reads_since_mux_change: Option<u32>,
    /// Seconds since the last mux change.
    pub time_since_mux_change: Option<f32>,
    /// Open pore level.
    pub open_pore_level: Option<f32>,
}

impl<R: ReferenceModel> TryFrom<&ReadRecord<R>> for RecordBuf {
    type Error = ReadError;

    fn try_from(record: &ReadRecord<R>) -> Result<Self, Self::Error> {
        let owned = |value: Option<&str>| value.map(str::to_owned);
        Ok(Self {
            read_id: ReadId(*record.read_id()?.as_bytes()),
            read_number: record.read_number()?,
            start: record.start()?,
            channel: record.channel()?,
            well: record.well()?,
            pore_type: owned(record.pore_type()?),
            calibration_offset: record.calibration_offset()?,
            calibration_scale: record.calibration_scale()?,
            median_before: record.median_before()?,
            end_reason: owned(record.end_reason()?),
            end_reason_forced: record.end_reason_forced()?,
            run_info: record.run_info()?.to_owned(),
            num_minknow_events: record.num_minknow_events()?,
            tracked_scaling_scale: record.tracked_scaling_scale()?,
            tracked_scaling_shift: record.tracked_scaling_shift()?,
            predicted_scaling_scale: record.predicted_scaling_scale()?,
            predicted_scaling_shift: record.predicted_scaling_shift()?,
            num_reads_since_mux_change: record.num_reads_since_mux_change()?,
            time_since_mux_change: record.time_since_mux_change()?,
            open_pore_level: record.open_pore_level()?,
        })
    }
}
