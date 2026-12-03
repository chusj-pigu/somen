//! Where FAST5 files keep signal and metadata.
//!
//! Multi-read FAST5 (from about September 2018, up to 4000 reads per file):
//!
//! ```text
//! /                                  attributes file_version ("2.0".."2.3"),
//!                                    file_type ("multi-read", 2.2 onwards)
//! /read_<uuid>/                      attributes run_id, pore_type (2.2 onwards)
//! /read_<uuid>/Raw                   attributes read_id, read_number, start_time,
//!                                    duration, start_mux, median_before, end_reason
//! /read_<uuid>/Raw/Signal            int16 dataset, gzip or VBZ compressed
//! /read_<uuid>/channel_id            attributes channel_number, digitisation,
//!                                    offset, range, sampling_rate
//! /read_<uuid>/context_tags          run-wide attributes (often a hard link to the
//! /read_<uuid>/tracking_id           first read's groups)
//! /read_<uuid>/Analyses/...          optional basecalls, ignored by somen
//! ```
//!
//! Single-read FAST5 (older files, one read per file; `pod5 convert fast5`
//! refuses these):
//!
//! ```text
//! /Raw/Reads/Read_<n>/               same attributes as multi-read Raw
//! /Raw/Reads/Read_<n>/Signal
//! /UniqueGlobalKey/channel_id
//! /UniqueGlobalKey/context_tags
//! /UniqueGlobalKey/tracking_id
//! ```
//!
//! Group and attribute names are listed here once so the reader and the
//! POD5 mapping in `docs/research/raw-formats.md` agree.

/// The two FAST5 layouts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Layout {
    /// Many reads per file, each in a `read_<uuid>` group at the root.
    MultiRead,
    /// One read per file under `Raw/Reads`, run metadata in
    /// `UniqueGlobalKey`.
    SingleRead,
}

impl Layout {
    /// Picks the layout from the names of the root group's members.
    ///
    /// Multi-read files have `read_<uuid>` groups at the root; single-read
    /// files have `Raw` and `UniqueGlobalKey`.
    pub fn from_root_members<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<Self> {
        let mut has_raw = false;
        let mut has_global = false;
        for name in names {
            if name.starts_with(MULTI_READ_PREFIX) {
                return Some(Self::MultiRead);
            }
            has_raw |= name == "Raw";
            has_global |= name == SINGLE_READ_GLOBAL;
        }
        (has_raw && has_global).then_some(Self::SingleRead)
    }
}

/// Prefix of each read group in a multi-read file.
pub const MULTI_READ_PREFIX: &str = "read_";
/// Group holding the reads of a single-read file.
pub const SINGLE_READ_READS: &str = "Raw/Reads";
/// Group holding run-wide groups in a single-read file.
pub const SINGLE_READ_GLOBAL: &str = "UniqueGlobalKey";
/// Root attribute holding the multi-read file version.
pub const FILE_VERSION: &str = "file_version";
/// Root attribute naming the layout, `"multi-read"` (file version 2.2+).
pub const FILE_TYPE: &str = "file_type";
/// Read group attribute with the run id. Falls back to
/// `tracking_id/run_id` when absent.
pub const RUN_ID: &str = "run_id";
/// Read group attribute with the pore type (file version 2.2+).
pub const PORE_TYPE: &str = "pore_type";

/// Raw signal dataset name within a read's `Raw` group.
pub const SIGNAL: &str = "Signal";
/// Per-read group with read attributes and the signal.
pub const RAW: &str = "Raw";
/// Per-read channel and calibration group.
pub const CHANNEL_ID: &str = "channel_id";
/// Run-wide experiment settings group.
pub const CONTEXT_TAGS: &str = "context_tags";
/// Run-wide device and software group.
pub const TRACKING_ID: &str = "tracking_id";

/// HDF5 filter id of VBZ compression. Client values are
/// `vbz_version, padding, integer_size, zig_zag, zstd_level`, normally
/// `0, 0, 2, 1, 1`.
pub const VBZ_FILTER_ID: u16 = 32020;
/// Bytes before the VBZ stream in each compressed chunk: the original
/// chunk size in bytes, u32 little-endian (`VbzSizedHeader`).
pub const VBZ_SIZED_HEADER_LEN: usize = 4;
/// HDF5 filter id of gzip (DEFLATE) compression.
pub const GZIP_FILTER_ID: u16 = 1;

/// Attributes of a read's `Raw` group.
pub mod raw {
    /// Read UUID as a string.
    pub const READ_ID: &str = "read_id";
    /// Per-channel read counter.
    pub const READ_NUMBER: &str = "read_number";
    /// Start, in samples since acquisition start. POD5 `start_sample`.
    pub const START_TIME: &str = "start_time";
    /// Length in samples. POD5 `num_samples`.
    pub const DURATION: &str = "duration";
    /// Well the read started in. POD5 `well`.
    pub const START_MUX: &str = "start_mux";
    /// Median current before the read. POD5 `median_before`.
    pub const MEDIAN_BEFORE: &str = "median_before";
    /// End reason (file version 2.2+), an HDF5 enum. Its numbering differs
    /// between file versions, so map it to POD5 `end_reason` by label, with
    /// `partial` becoming `unknown`.
    pub const END_REASON: &str = "end_reason";
}

/// Attributes of a read's `channel_id` group.
pub mod channel_id {
    /// Channel number, stored as a string. POD5 `channel`.
    pub const CHANNEL_NUMBER: &str = "channel_number";
    /// ADC digitisation. POD5 has no field for it: pod5 convert sets run
    /// info `adc_min`/`adc_max` to -4096/4095 when it is 8192 (MinION) and
    /// 0/2047 otherwise (PromethION).
    pub const DIGITISATION: &str = "digitisation";
    /// ADC offset. POD5 `calibration_offset`.
    pub const OFFSET: &str = "offset";
    /// ADC range in pA. POD5 `calibration_scale * digitisation`.
    pub const RANGE: &str = "range";
    /// Samples per second, a float. POD5 run info `sample_rate` (u16).
    pub const SAMPLING_RATE: &str = "sampling_rate";
}

/// Attributes of the `tracking_id` group used for the POD5 run info.
pub mod tracking_id {
    /// Run identifier. POD5 run info `acquisition_id`.
    pub const RUN_ID: &str = "run_id";
    /// Acquisition start, ISO 8601. POD5 `acquisition_start_time`.
    pub const EXP_START_TIME: &str = "exp_start_time";
    /// Flow cell id. POD5 `flow_cell_id`.
    pub const FLOW_CELL_ID: &str = "flow_cell_id";
    /// Sample id. POD5 `sample_id`.
    pub const SAMPLE_ID: &str = "sample_id";
    /// Protocol run id. POD5 `protocol_run_id`.
    pub const PROTOCOL_RUN_ID: &str = "protocol_run_id";
    /// Protocol start, ISO 8601. POD5 `protocol_start_time`.
    pub const PROTOCOL_START_TIME: &str = "protocol_start_time";
    /// Protocol script. POD5 `protocol_name`.
    pub const EXP_SCRIPT_NAME: &str = "exp_script_name";
    /// Device id. POD5 `sequencer_position`.
    pub const DEVICE_ID: &str = "device_id";
    /// Device type. POD5 `sequencer_position_type`.
    pub const DEVICE_TYPE: &str = "device_type";
    /// Host serial. POD5 `system_name`.
    pub const HOST_PRODUCT_SERIAL_NUMBER: &str = "host_product_serial_number";
    /// Host product. POD5 `system_type`.
    pub const HOST_PRODUCT_CODE: &str = "host_product_code";
    /// Flow cell product code. POD5 `flow_cell_product_code`.
    pub const FLOW_CELL_PRODUCT_CODE: &str = "flow_cell_product_code";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_layout_from_root_members() {
        assert_eq!(
            Layout::from_root_members(["read_0f3c", "read_9ab1"]),
            Some(Layout::MultiRead)
        );
        assert_eq!(
            Layout::from_root_members(["PreviousReadInfo", "Raw", "UniqueGlobalKey"]),
            Some(Layout::SingleRead)
        );
        assert_eq!(Layout::from_root_members(["data"]), None);
    }
}
