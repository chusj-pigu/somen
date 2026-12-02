//! POD5 run-info records.
//!
//! One run-info record describes an acquisition (flow cell, sample, protocol,
//! sample rate). Reads refer to it by acquisition id, like SAM read groups.

use crate::{
    io::reader::{ConcurrencyMode, Local},
    record::batch::columns::RunInfoColumns,
};

/// A lazily decoded, zero-copy run-info record.
///
/// `M` is the reader's concurrency mode. It defaults to the single-threaded
/// [`Local`] mode.
pub type Record<M = Local> =
    crate::record::RunInfoRecord<<M as ConcurrencyMode>::InitialReferenceModel<RunInfoColumns>>;

/// Iterator over records, returned by the [`Reader`](crate::Reader).
pub type Records<M = Local> = crate::record::iter::RunInfoTableIter<M>;

pub use crate::record::{RunInfoColumnError as ColumnError, RunInfoError as Error};

/// An owned run-info record, like a noodles `RecordBuf`.
///
/// Built from a [`Record`] with `TryFrom`, edited freely, and accepted by the
/// writer. Map-valued fields keep their on-disk order and duplicate keys.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordBuf {
    /// Unique identifier of the acquisition; reads refer to it.
    pub acquisition_id: String,
    /// Acquisition start, in milliseconds since the Unix epoch.
    pub acquisition_start_time: i64,
    /// Maximum ADC value.
    pub adc_max: i16,
    /// Minimum ADC value.
    pub adc_min: i16,
    /// Context tags recorded by MinKNOW.
    pub context_tags: Vec<(String, String)>,
    /// Experiment name.
    pub experiment_name: Option<String>,
    /// Flow cell identifier.
    pub flow_cell_id: String,
    /// Flow cell product code.
    pub flow_cell_product_code: String,
    /// Protocol name.
    pub protocol_name: Option<String>,
    /// Protocol run identifier.
    pub protocol_run_id: String,
    /// Protocol start, in milliseconds since the Unix epoch.
    pub protocol_start_time: i64,
    /// Sample identifier.
    pub sample_id: Option<String>,
    /// Samples per second.
    pub sample_rate: u16,
    /// Sequencing kit.
    pub sequencing_kit: String,
    /// Sequencer position.
    pub sequencer_position: String,
    /// Sequencer position type.
    pub sequencer_position_type: Option<String>,
    /// Software that acquired the data.
    pub software: Option<String>,
    /// Host system name.
    pub system_name: Option<String>,
    /// Host system type.
    pub system_type: String,
    /// Tracking identifiers recorded by MinKNOW.
    pub tracking_id: Vec<(String, String)>,
}

impl<R: crate::io::reader::ReferenceModel> TryFrom<&crate::record::RunInfoRecord<R>> for RecordBuf {
    type Error = Error;

    fn try_from(record: &crate::record::RunInfoRecord<R>) -> Result<Self, Self::Error> {
        fn pairs(map: Option<crate::record::types::FlatMap<'_>>) -> Vec<(String, String)> {
            map.map(|map| {
                map.iter()
                    .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                    .collect()
            })
            .unwrap_or_default()
        }
        let owned = |value: Option<&str>| value.map(str::to_owned);

        Ok(Self {
            acquisition_id: record.acquisition_id()?.to_owned(),
            acquisition_start_time: record.acquisition_start_time()?,
            adc_max: record.adc_max()?,
            adc_min: record.adc_min()?,
            context_tags: pairs(record.context_tags()?),
            experiment_name: owned(record.experiment_name()?),
            flow_cell_id: record.flow_cell_id()?.to_owned(),
            flow_cell_product_code: record.flow_cell_product_code()?.to_owned(),
            protocol_name: owned(record.protocol_name()?),
            protocol_run_id: record.protocol_run_id()?.to_owned(),
            protocol_start_time: record.protocol_start_time()?,
            sample_id: owned(record.sample_id()?),
            sample_rate: record.sample_rate()?,
            sequencing_kit: record.sequencing_kit()?.to_owned(),
            sequencer_position: record.sequencer_position()?.to_owned(),
            sequencer_position_type: owned(record.sequencer_position_type()?),
            software: owned(record.software()?),
            system_name: owned(record.system_name()?),
            system_type: record.system_type()?.to_owned(),
            tracking_id: pairs(record.tracking_id()?),
        })
    }
}
