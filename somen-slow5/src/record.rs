//! SLOW5/BLOW5 records.

use std::{error, fmt, ops::Range, sync::Arc};

use somen_core::Calibration;

use crate::{
    aux::{self, AuxError, AuxField, AuxType, AuxValue},
    codec::{self, CodecError},
    header::{Header, ReadGroup, SignalCompression},
};

/// The signal of a record: still encoded (BLOW5) or already decoded
/// (SLOW5 text).
#[derive(Clone, Debug, PartialEq)]
enum Signal {
    Encoded {
        range: Range<usize>,
        compression: SignalCompression,
    },
    Decoded(Vec<i16>),
}

/// A record's metadata, owned and editable, for writing.
///
/// Holds everything but the signal, which the writer takes separately
/// (`Writer::write_record(&buf, &samples)`, or `Writer::copy_record(&buf,
/// &source)` to keep the source's encoded signal), as in somen-pod5
/// (ADR 0001, section 8a).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecordBuf {
    /// Read id.
    pub read_id: String,
    /// Index of the read's group in the header.
    pub read_group: u32,
    /// ADC digitisation.
    pub digitisation: f64,
    /// ADC offset.
    pub offset: f64,
    /// ADC range.
    pub range: f64,
    /// Sampling rate in Hz.
    pub sampling_rate: f64,
    /// Auxiliary values, parallel to the header's auxiliary fields.
    pub aux: Vec<AuxValue>,
}

impl From<&Record> for RecordBuf {
    fn from(record: &Record) -> Self {
        Self {
            read_id: record.read_id.clone(),
            read_group: record.read_group,
            digitisation: record.digitisation,
            offset: record.offset,
            range: record.range,
            sampling_rate: record.sampling_rate,
            aux: record.aux.clone(),
        }
    }
}

impl RecordBuf {
    /// Sets auxiliary field `name` of `header`'s schema, returning `false`
    /// if the header does not declare it. Missing values are filled up to
    /// the header's field count first.
    pub fn set_aux(&mut self, header: &Header, name: &str, value: AuxValue) -> bool {
        let Some(i) = header.aux_index(name) else {
            return false;
        };
        if self.aux.len() < header.aux_fields().len() {
            self.aux
                .resize(header.aux_fields().len(), AuxValue::Missing);
        }
        self.aux[i] = value;
        true
    }
}

/// One read: the eight primary fields, auxiliary values, and the signal.
///
/// BLOW5 signal stays encoded until asked for, as in somen-pod5, so
/// iterating records to read metadata does not pay for signal decoding.
///
/// Accessors that correspond to POD5 read fields use the POD5 names
/// (`channel`, `well`, `start_sample`, `num_samples`, ...), so code written
/// against `somen_pod5::read::Record` reads the same way.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    buf: Vec<u8>,
    read_id: String,
    read_group: u32,
    digitisation: f64,
    offset: f64,
    range: f64,
    sampling_rate: f64,
    signal: Signal,
    header: Option<Arc<Header>>,
    aux: Vec<AuxValue>,
}

impl Default for Record {
    fn default() -> Self {
        Self {
            buf: Vec::new(),
            read_id: String::new(),
            read_group: 0,
            digitisation: 0.0,
            offset: 0.0,
            range: 0.0,
            sampling_rate: 0.0,
            signal: Signal::Decoded(Vec::new()),
            header: None,
            aux: Vec::new(),
        }
    }
}

impl Record {
    /// Read identifier. A UUID in files from ONT data, but SLOW5 allows any
    /// string.
    pub fn read_id(&self) -> &str {
        &self.read_id
    }

    /// Index of this read's group (run) in the header.
    pub fn read_group(&self) -> u32 {
        self.read_group
    }

    /// ADC quantisation levels.
    pub fn digitisation(&self) -> f64 {
        self.digitisation
    }

    /// ADC offset; POD5 `calibration_offset`.
    pub fn offset(&self) -> f64 {
        self.offset
    }

    /// Full-scale range in pA.
    pub fn range(&self) -> f64 {
        self.range
    }

    /// Samples per second.
    pub fn sampling_rate(&self) -> f64 {
        self.sampling_rate
    }

    /// Picoamp calibration: `pA = (raw + offset) * range / digitisation`.
    pub fn calibration(&self) -> Calibration {
        Calibration::from_range(self.digitisation, self.offset, self.range)
    }

    /// POD5 `calibration_scale`: `range / digitisation`.
    pub fn calibration_scale(&self) -> f64 {
        self.range / self.digitisation
    }

    /// Number of signal samples, read from the signal header without
    /// decoding.
    pub fn num_samples(&self) -> Result<usize, RecordError> {
        match &self.signal {
            Signal::Decoded(samples) => Ok(samples.len()),
            Signal::Encoded { range, compression } => {
                Ok(codec::signal_len(*compression, &self.buf[range.clone()])?)
            }
        }
    }

    /// Decodes the signal, appending raw ADC samples to `out`.
    pub fn read_signal(&self, out: &mut Vec<i16>) -> Result<(), RecordError> {
        match &self.signal {
            Signal::Decoded(samples) => out.extend_from_slice(samples),
            Signal::Encoded { range, compression } => {
                codec::decode_signal(*compression, &self.buf[range.clone()], out)?
            }
        }
        Ok(())
    }

    /// The raw ADC signal.
    pub fn signal(&self) -> Result<Vec<i16>, RecordError> {
        let mut out = Vec::new();
        self.read_signal(&mut out)?;
        Ok(out)
    }

    /// The signal in picoamps.
    pub fn signal_pa(&self) -> Result<Vec<f32>, RecordError> {
        let calibration = self.calibration();
        Ok(self
            .signal()?
            .into_iter()
            .map(|raw| calibration.to_pa(raw))
            .collect())
    }

    /// Auxiliary fields declared by the header, in record order.
    pub fn aux_fields(&self) -> &[AuxField] {
        self.header.as_deref().map_or(&[], Header::aux_fields)
    }

    /// The header of the file this record came from, if it was read from
    /// one.
    pub fn header(&self) -> Option<&Header> {
        self.header.as_deref()
    }

    /// This read's group (run) from the header.
    pub fn group(&self) -> Option<&ReadGroup> {
        self.header()?
            .read_groups()
            .get(usize::try_from(self.read_group).ok()?)
    }

    /// Auxiliary values, parallel to [`Record::aux_fields`].
    pub fn aux_values(&self) -> &[AuxValue] {
        &self.aux
    }

    /// The value of auxiliary field `name`, or `None` if the header does not
    /// declare it or the value is missing.
    pub fn aux(&self, name: &str) -> Option<&AuxValue> {
        self.aux_fields()
            .iter()
            .position(|field| field.name == name)
            .map(|i| &self.aux[i])
            .filter(|value| **value != AuxValue::Missing)
    }

    /// Label of enum field `name`, such as `end_reason`.
    pub fn aux_label(&self, name: &str) -> Option<&str> {
        let fields = self.aux_fields();
        let i = fields.iter().position(|field| field.name == name)?;
        match (&fields[i].ty, &self.aux[i]) {
            (AuxType::Enum(labels), AuxValue::Enum(v)) => {
                labels.get(usize::from(*v)).map(String::as_str)
            }
            _ => None,
        }
    }

    /// POD5 `channel`, from `channel_number` (stored as a string).
    pub fn channel(&self) -> Option<u16> {
        match self.aux("channel_number")? {
            AuxValue::String(s) => s.trim().parse().ok(),
            other => other.as_u64().and_then(|v| u16::try_from(v).ok()),
        }
    }

    /// POD5 `well`, from `start_mux`.
    pub fn well(&self) -> Option<u8> {
        self.aux("start_mux")?
            .as_u64()
            .and_then(|v| u8::try_from(v).ok())
    }

    /// POD5 `read_number`.
    pub fn read_number(&self) -> Option<u32> {
        self.aux("read_number")?
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
    }

    /// POD5 `start_sample`, from `start_time` (in samples).
    pub fn start_sample(&self) -> Option<u64> {
        self.aux("start_time")?.as_u64()
    }

    /// POD5 `median_before`.
    pub fn median_before(&self) -> Option<f64> {
        self.aux("median_before")?.as_f64()
    }

    /// End reason label as stored, such as `signal_positive`. Map to POD5
    /// end reasons by label: numbering differs between files.
    pub fn end_reason(&self) -> Option<&str> {
        self.aux_label("end_reason")
    }

    /// POD5 `num_minknow_events`.
    pub fn num_minknow_events(&self) -> Option<u64> {
        self.aux("num_minknow_events")?.as_u64()
    }

    /// POD5 `num_reads_since_mux_change`.
    pub fn num_reads_since_mux_change(&self) -> Option<u32> {
        self.aux("num_reads_since_mux_change")?
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
    }

    /// POD5 `time_since_mux_change`, in seconds.
    pub fn time_since_mux_change(&self) -> Option<f64> {
        self.aux("time_since_mux_change")?.as_f64()
    }

    /// POD5 `tracked_scaling_scale`.
    pub fn tracked_scaling_scale(&self) -> Option<f64> {
        self.aux("tracked_scaling_scale")?.as_f64()
    }

    /// POD5 `tracked_scaling_shift`.
    pub fn tracked_scaling_shift(&self) -> Option<f64> {
        self.aux("tracked_scaling_shift")?.as_f64()
    }

    /// POD5 `predicted_scaling_scale`.
    pub fn predicted_scaling_scale(&self) -> Option<f64> {
        self.aux("predicted_scaling_scale")?.as_f64()
    }

    /// POD5 `predicted_scaling_shift`.
    pub fn predicted_scaling_shift(&self) -> Option<f64> {
        self.aux("predicted_scaling_shift")?.as_f64()
    }

    /// Parses an uncompressed BLOW5 record held in `self.buf`.
    pub(crate) fn parse_binary(
        &mut self,
        header: &Arc<Header>,
        compression: SignalCompression,
    ) -> Result<(), RecordError> {
        let buf = &self.buf;
        let mut at: usize = 0;
        let mut take = |n: usize, field: &'static str| -> Result<Range<usize>, RecordError> {
            let range = at..at.checked_add(n).ok_or(RecordError::Truncated(field))?;
            if range.end > buf.len() {
                return Err(RecordError::Truncated(field));
            }
            at = range.end;
            Ok(range)
        };
        let id_len = u16::from_le_bytes(bytes(buf, take(2, "read_id")?)) as usize;
        let id = take(id_len, "read_id")?;
        let read_group = u32::from_le_bytes(bytes(buf, take(4, "read_group")?));
        let mut f64_field = |name| -> Result<f64, RecordError> {
            Ok(f64::from_le_bytes(bytes(buf, take(8, name)?)))
        };
        let digitisation = f64_field("digitisation")?;
        let offset = f64_field("offset")?;
        let range = f64_field("range")?;
        let sampling_rate = f64_field("sampling_rate")?;
        let len = u64::from_le_bytes(bytes(buf, take(8, "len_raw_signal")?));
        // With signal compression the stored length is in bytes, not samples
        // (slow5lib slow5_rec_parse).
        let signal_bytes = match compression {
            SignalCompression::None => len.checked_mul(2),
            _ => Some(len),
        }
        .and_then(|n| usize::try_from(n).ok())
        .ok_or(RecordError::Truncated("raw_signal"))?;
        let signal = take(signal_bytes, "raw_signal")?;

        let mut aux = std::mem::take(&mut self.aux);
        aux.clear();
        for field in header.aux_fields() {
            let (value, used) = aux::read_binary(field, &buf[at..])?;
            aux.push(value);
            at += used;
        }

        self.read_id.clear();
        self.read_id
            .push_str(std::str::from_utf8(&buf[id]).map_err(|_| RecordError::ReadIdNotUtf8)?);
        self.read_group = read_group;
        self.digitisation = digitisation;
        self.offset = offset;
        self.range = range;
        self.sampling_rate = sampling_rate;
        self.signal = Signal::Encoded {
            range: signal,
            compression,
        };
        self.header = Some(Arc::clone(header));
        self.aux = aux;
        Ok(())
    }

    pub(crate) fn buf_mut(&mut self) -> &mut Vec<u8> {
        &mut self.buf
    }

    /// The still-encoded BLOW5 signal payload and its compression, or
    /// `None` for SLOW5 text records, whose signal is already decoded.
    pub(crate) fn encoded_signal(&self) -> Option<(SignalCompression, &[u8])> {
        match &self.signal {
            Signal::Encoded { range, compression } => {
                Some((*compression, &self.buf[range.clone()]))
            }
            Signal::Decoded(_) => None,
        }
    }

    /// Parses one SLOW5 text record (without its newline).
    pub(crate) fn parse_text(
        &mut self,
        line: &str,
        header: &Arc<Header>,
    ) -> Result<(), RecordError> {
        let mut columns = line.split('\t');
        let mut next = |name: &'static str| columns.next().ok_or(RecordError::Truncated(name));
        let read_id = next("read_id")?;
        let read_group = parse(next("read_group")?, "read_group")?;
        let digitisation = parse(next("digitisation")?, "digitisation")?;
        let offset = parse(next("offset")?, "offset")?;
        let range = parse(next("range")?, "range")?;
        let sampling_rate = parse(next("sampling_rate")?, "sampling_rate")?;
        let len: usize = parse(next("len_raw_signal")?, "len_raw_signal")?;
        let signal_text = next("raw_signal")?;
        let mut samples = match std::mem::replace(&mut self.signal, Signal::Decoded(Vec::new())) {
            Signal::Decoded(mut v) => {
                v.clear();
                v
            }
            Signal::Encoded { .. } => Vec::new(),
        };
        samples.reserve(len);
        if len > 0 {
            for item in signal_text.split(',') {
                samples.push(parse(item, "raw_signal")?);
            }
        }
        if samples.len() != len {
            return Err(RecordError::SignalLength {
                expected: len,
                actual: samples.len(),
            });
        }
        let mut aux = std::mem::take(&mut self.aux);
        aux.clear();
        for field in header.aux_fields() {
            let text = columns
                .next()
                .ok_or_else(|| AuxError::MissingField(field.name.clone()))?;
            aux.push(aux::parse_text(field, text)?);
        }

        self.buf.clear();
        self.read_id.clear();
        self.read_id.push_str(read_id);
        self.read_group = read_group;
        self.digitisation = digitisation;
        self.offset = offset;
        self.range = range;
        self.sampling_rate = sampling_rate;
        self.signal = Signal::Decoded(samples);
        self.header = Some(Arc::clone(header));
        self.aux = aux;
        Ok(())
    }
}

fn bytes<const N: usize>(buf: &[u8], range: Range<usize>) -> [u8; N] {
    buf[range].try_into().unwrap()
}

fn parse<T: std::str::FromStr>(text: &str, field: &'static str) -> Result<T, RecordError> {
    text.parse().map_err(|_| RecordError::BadField {
        field,
        text: text.chars().take(32).collect(),
    })
}

/// Error parsing a record or decoding its signal.
#[derive(Debug)]
#[non_exhaustive]
pub enum RecordError {
    /// The record ends inside the named primary field.
    Truncated(&'static str),
    /// The read id is not UTF-8.
    ReadIdNotUtf8,
    /// A SLOW5 primary field does not parse.
    BadField {
        /// Field name.
        field: &'static str,
        /// Start of the offending text.
        text: String,
    },
    /// A SLOW5 signal has a different number of samples than
    /// `len_raw_signal`.
    SignalLength {
        /// `len_raw_signal`.
        expected: usize,
        /// Samples present.
        actual: usize,
    },
    /// An auxiliary field is malformed.
    Aux(AuxError),
    /// Decompression or signal decoding failed.
    Codec(CodecError),
}

impl fmt::Display for RecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated(field) => write!(f, "record ends inside field {field}"),
            Self::ReadIdNotUtf8 => f.write_str("read id is not UTF-8"),
            Self::BadField { field, text } => write!(f, "invalid {field} {text:?}"),
            Self::SignalLength { expected, actual } => {
                write!(
                    f,
                    "signal has {actual} samples, len_raw_signal is {expected}"
                )
            }
            Self::Aux(_) => f.write_str("invalid auxiliary field"),
            Self::Codec(_) => f.write_str("cannot decode record"),
        }
    }
}

impl error::Error for RecordError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::Aux(e) => Some(e),
            Self::Codec(e) => Some(e),
            _ => None,
        }
    }
}

impl From<AuxError> for RecordError {
    fn from(e: AuxError) -> Self {
        Self::Aux(e)
    }
}

impl From<CodecError> for RecordError {
    fn from(e: CodecError) -> Self {
        Self::Codec(e)
    }
}

impl From<RecordError> for std::io::Error {
    fn from(e: RecordError) -> Self {
        std::io::Error::new(std::io::ErrorKind::InvalidData, e)
    }
}
