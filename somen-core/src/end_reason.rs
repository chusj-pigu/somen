//! Read end reasons.

use std::{error, fmt, str::FromStr};

/// Why MinKNOW ended a read, using POD5's labels.
///
/// FAST5 and SLOW5 store end reasons as enums whose numbering differs
/// between files and versions, so map them by label with
/// [`EndReason::from_label`], never by number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum EndReason {
    /// `unknown`.
    Unknown,
    /// `mux_change`.
    MuxChange,
    /// `unblock_mux_change`.
    UnblockMuxChange,
    /// `data_service_unblock_mux_change`.
    DataServiceUnblockMuxChange,
    /// `signal_positive`.
    SignalPositive,
    /// `signal_negative`.
    SignalNegative,
    /// `api_request`.
    ApiRequest,
    /// `device_data_error`.
    DeviceDataError,
    /// `analysis_config_change`.
    AnalysisConfigChange,
    /// `paused`.
    Paused,
}

impl EndReason {
    /// Every end reason, in POD5's dictionary order.
    pub const ALL: [Self; 10] = [
        Self::Unknown,
        Self::MuxChange,
        Self::UnblockMuxChange,
        Self::DataServiceUnblockMuxChange,
        Self::SignalPositive,
        Self::SignalNegative,
        Self::ApiRequest,
        Self::DeviceDataError,
        Self::AnalysisConfigChange,
        Self::Paused,
    ];

    /// The POD5 label, such as `signal_positive`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::MuxChange => "mux_change",
            Self::UnblockMuxChange => "unblock_mux_change",
            Self::DataServiceUnblockMuxChange => "data_service_unblock_mux_change",
            Self::SignalPositive => "signal_positive",
            Self::SignalNegative => "signal_negative",
            Self::ApiRequest => "api_request",
            Self::DeviceDataError => "device_data_error",
            Self::AnalysisConfigChange => "analysis_config_change",
            Self::Paused => "paused",
        }
    }

    /// Maps a label from any format to an end reason.
    ///
    /// Matches POD5 labels ignoring ASCII case and surrounding whitespace,
    /// and maps FAST5's `partial` to [`EndReason::Unknown`], as pod5's
    /// converter does. Returns `None` for labels it does not know, so callers
    /// can decide whether to fail or fall back to `Unknown` with a warning.
    pub fn from_label(label: &str) -> Option<Self> {
        let label = label.trim();
        if label.eq_ignore_ascii_case("partial") {
            return Some(Self::Unknown);
        }
        Self::ALL
            .into_iter()
            .find(|reason| reason.as_str().eq_ignore_ascii_case(label))
    }
}

impl fmt::Display for EndReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for EndReason {
    type Err = ParseEndReasonError;

    /// Same as [`EndReason::from_label`], with an error for unknown labels.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_label(s).ok_or_else(|| ParseEndReasonError(s.to_owned()))
    }
}

/// An end reason label that [`EndReason::from_label`] does not know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseEndReasonError(pub String);

impl fmt::Display for ParseEndReasonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown end reason {:?}", self.0)
    }
}

impl error::Error for ParseEndReasonError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_round_trip_and_map_aliases() {
        for reason in EndReason::ALL {
            assert_eq!(EndReason::from_label(reason.as_str()), Some(reason));
            assert_eq!(reason.to_string().parse::<EndReason>(), Ok(reason));
        }
        assert_eq!(EndReason::from_label("partial"), Some(EndReason::Unknown));
        assert_eq!(
            EndReason::from_label(" Signal_Positive "),
            Some(EndReason::SignalPositive)
        );
        assert_eq!(EndReason::from_label("tea_break"), None);
        assert!("tea_break".parse::<EndReason>().is_err());
    }
}
