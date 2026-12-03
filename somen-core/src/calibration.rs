//! Conversion of raw ADC values to picoamps.

/// Calibration of one channel: how raw ADC values map to current.
///
/// Every format stores the same relation,
/// `pA = (raw + offset) * scale` with `scale = range / digitisation`,
/// but spells it differently:
///
/// - FAST5 (`channel_id` attributes) and SLOW5/BLOW5 (primary fields) store
///   `digitisation`, `offset` and `range`.
/// - POD5 stores `calibration.offset` and `calibration.scale`, plus
///   `digitisation` in the run info. `range` is `scale * digitisation`.
///
/// Converting between the two forms is exact up to floating-point rounding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Calibration {
    /// ADC offset added to raw values before scaling.
    pub offset: f64,
    /// Picoamps per ADC unit.
    pub scale: f64,
}

impl Calibration {
    /// Calibration from FAST5 / SLOW5 style `digitisation`, `offset` and
    /// `range`.
    pub fn from_range(digitisation: f64, offset: f64, range: f64) -> Self {
        Self {
            offset,
            scale: range / digitisation,
        }
    }

    /// The FAST5 / SLOW5 `range` for a given `digitisation`.
    pub fn range(&self, digitisation: f64) -> f64 {
        self.scale * digitisation
    }

    /// Converts one raw ADC value to picoamps.
    pub fn to_pa(&self, raw: i16) -> f32 {
        ((f64::from(raw) + self.offset) * self.scale) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_and_scale_round_trip() {
        let c = Calibration::from_range(8192.0, 4.0, 1467.61);
        assert!((c.scale - 1467.61 / 8192.0).abs() < 1e-12);
        assert!((c.range(8192.0) - 1467.61).abs() < 1e-9);
    }

    #[test]
    fn converts_raw_to_pa() {
        let c = Calibration {
            offset: -10.0,
            scale: 0.5,
        };
        assert_eq!(c.to_pa(110), 50.0);
    }
}
