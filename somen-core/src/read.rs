//! A format-independent view of a read.

use std::io;

use crate::{Calibration, ReadId};

/// A read from any raw signal format.
///
/// Each format crate implements this for its own record type, so code such
/// as a CLI can list, filter or convert reads without knowing the format.
/// It follows noodles' `alignment::Record` traits: accessors are fallible
/// because records decode fields lazily, and errors are [`io::Error`]s.
///
/// Field names and value types are POD5's, since POD5 is the richest format.
/// Formats with wider types are narrowed (SLOW5 doubles become `f32`), and
/// fields a format lacks are `None`. The format crates' own record types keep
/// the exact stored values.
pub trait Record {
    /// The read id. Fails if the format stores a string that is not a UUID.
    fn read_id(&self) -> io::Result<ReadId>;

    /// MinKNOW's read number on its channel.
    fn read_number(&self) -> io::Result<Option<u32>>;

    /// Channel, from 1.
    fn channel(&self) -> io::Result<Option<u16>>;

    /// Well (mux) within the channel, from 1.
    fn well(&self) -> io::Result<Option<u8>>;

    /// Pore type label.
    fn pore_type(&self) -> io::Result<Option<&str>>;

    /// First sample of the read, counted from the start of its run.
    fn start_sample(&self) -> io::Result<Option<u64>>;

    /// Number of signal samples.
    fn num_samples(&self) -> io::Result<u64>;

    /// End reason label as stored. Map it with
    /// [`EndReason::from_label`](crate::EndReason::from_label).
    fn end_reason(&self) -> io::Result<Option<&str>>;

    /// Whether the end reason was forced.
    fn end_reason_forced(&self) -> io::Result<Option<bool>>;

    /// Identifier of the run (POD5 acquisition id, SLOW5 read group
    /// `run_id`).
    fn run_id(&self) -> io::Result<Option<&str>>;

    /// POD5 `calibration_offset`.
    fn calibration_offset(&self) -> io::Result<f32>;

    /// POD5 `calibration_scale`, picoamps per ADC unit.
    fn calibration_scale(&self) -> io::Result<f32>;

    /// Calibration for converting raw samples to picoamps.
    fn calibration(&self) -> io::Result<Calibration> {
        Ok(Calibration {
            offset: f64::from(self.calibration_offset()?),
            scale: f64::from(self.calibration_scale()?),
        })
    }

    /// Median current before the read, in picoamps.
    fn median_before(&self) -> io::Result<Option<f32>>;

    /// Open pore level, in picoamps.
    fn open_pore_level(&self) -> io::Result<Option<f32>>;

    /// MinKNOW's tracked scaling scale.
    fn tracked_scaling_scale(&self) -> io::Result<Option<f32>>;

    /// MinKNOW's tracked scaling shift.
    fn tracked_scaling_shift(&self) -> io::Result<Option<f32>>;

    /// MinKNOW's predicted scaling scale.
    fn predicted_scaling_scale(&self) -> io::Result<Option<f32>>;

    /// MinKNOW's predicted scaling shift.
    fn predicted_scaling_shift(&self) -> io::Result<Option<f32>>;

    /// Reads on this channel since the last mux change.
    fn num_reads_since_mux_change(&self) -> io::Result<Option<u32>>;

    /// Seconds since the last mux change.
    fn time_since_mux_change(&self) -> io::Result<Option<f32>>;

    /// MinKNOW events in the read.
    fn num_minknow_events(&self) -> io::Result<Option<u64>>;

    /// Decodes the raw ADC signal into `buf`, replacing its contents.
    fn read_signal(&self, buf: &mut Vec<i16>) -> io::Result<()>;
}
