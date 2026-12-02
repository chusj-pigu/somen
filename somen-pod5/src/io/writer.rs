//! POD5 writer (ADR 0001 sections 8 and 8a).
//!
//! ```no_run
//! use somen_pod5::{self as pod5, io::reader::Builder};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let reader = Builder::default().build_from_path("in.pod5")?;
//! let mut header = reader.header().clone();
//! header.run_infos_mut()[0].sample_id = Some("S1".into());
//!
//! let mut writer = pod5::io::Writer::new(std::fs::File::create("out.pod5")?);
//! writer.write_header(&header)?;
//! for result in reader.reads() {
//!     let record = result?;
//!     let buf = pod5::read::RecordBuf::try_from(&record)?;
//!     writer.copy_record(&buf, &record)?;
//! }
//! writer.finish()?;
//! # Ok(())
//! # }
//! ```

use std::{
    collections::{HashMap, HashSet},
    error::Error,
    fmt::{self, Display, Formatter},
    io::{self, Write},
    sync::Arc,
};

use arrow::{
    array::{
        ArrayRef, BooleanBuilder, DictionaryArray, FixedSizeBinaryBuilder, Float32Builder,
        Int16Array, Int16Builder, LargeBinaryBuilder, ListBuilder, MapBuilder, MapFieldNames,
        RecordBatch, StringArray, StringBuilder, TimestampMillisecondBuilder, UInt8Builder,
        UInt16Builder, UInt32Builder, UInt64Builder,
    },
    datatypes::{DataType, Field, Int16Type, Schema, TimeUnit},
    error::ArrowError,
    ipc::writer::FileWriter,
};

use crate::{
    Header,
    file::container::SIGNATURE,
    io::{
        flatbuffer::{ContentType, Format, footer_builder},
        reader::ReferenceModel,
        vendor,
    },
    read::{ReadId, ReadSignalError, RecordBuf},
    record::{ReadRecord, types::LargeData},
    run_info,
};

/// The POD5 format version whose table layout this writer produces.
pub const POD5_VERSION: &str = "0.3.36";

/// Samples per signal chunk, matching the reference writer.
pub const SIGNAL_CHUNK_SIZE: usize = 102_400;

const SIGNAL_BATCH_ROWS: usize = 100;
const READ_BATCH_ROWS: usize = 1_000;
const FOOTER_MAGIC: &[u8; 8] = b"FOOTER\0\0";

/// End reasons the POD5 format defines.
pub const END_REASONS: &[&str] = &[
    "unknown",
    "mux_change",
    "unblock_mux_change",
    "data_service_unblock_mux_change",
    "signal_positive",
    "signal_negative",
    "api_request",
    "device_data_error",
    "analysis_config_change",
    "paused",
];

/// An error raised while writing a POD5 file.
#[derive(Debug)]
pub enum WriteError {
    /// The underlying output failed.
    Io(io::Error),
    /// Arrow could not encode a table.
    Arrow(ArrowError),
    /// `write_header` was not called before writing records.
    MissingHeader,
    /// `write_header` was called twice.
    HeaderAlreadyWritten,
    /// Two run-info records share an acquisition id.
    DuplicateAcquisitionId(String),
    /// A read refers to an acquisition id that is not in the header.
    UnknownRunInfo {
        read_id: ReadId,
        acquisition_id: String,
    },
    /// Two reads share a read id.
    DuplicateReadId(ReadId),
    /// A read's end reason is not one of [`END_REASONS`].
    InvalidEndReason { read_id: ReadId, end_reason: String },
    /// A source read's signal could not be copied.
    SourceSignal(ReadSignalError),
    /// A table grew past what POD5 can address.
    TooLarge(&'static str),
}

impl Display for WriteError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(_) => f.write_str("I/O error"),
            Self::Arrow(_) => f.write_str("Arrow encoding error"),
            Self::MissingHeader => f.write_str("write_header must be called before records"),
            Self::HeaderAlreadyWritten => f.write_str("header already written"),
            Self::DuplicateAcquisitionId(id) => write!(f, "duplicate acquisition id {id:?}"),
            Self::UnknownRunInfo {
                read_id,
                acquisition_id,
            } => write!(
                f,
                "read {read_id} refers to acquisition id {acquisition_id:?}, which is not in the header"
            ),
            Self::DuplicateReadId(id) => write!(f, "duplicate read id {id}"),
            Self::InvalidEndReason {
                read_id,
                end_reason,
            } => write!(f, "read {read_id} has unknown end reason {end_reason:?}"),
            Self::SourceSignal(_) => f.write_str("cannot copy source signal"),
            Self::TooLarge(what) => write!(f, "{what} is too large"),
        }
    }
}

impl Error for WriteError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Arrow(error) => Some(error),
            Self::SourceSignal(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for WriteError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<ArrowError> for WriteError {
    fn from(error: ArrowError) -> Self {
        Self::Arrow(error)
    }
}

impl From<WriteError> for io::Error {
    fn from(error: WriteError) -> Self {
        match error {
            WriteError::Io(error) => error,
            other => io::Error::new(io::ErrorKind::InvalidData, other),
        }
    }
}

/// Counts bytes written so table offsets are known without seeking.
struct Counting<W> {
    inner: W,
    position: u64,
}

impl<W: Write> Write for Counting<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.position += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<W: Write> Counting<W> {
    /// Pads to an 8-byte boundary, then writes the section marker.
    fn end_section(&mut self, marker: &[u8; 16]) -> io::Result<()> {
        let padding = (8 - (self.position % 8) as usize) % 8;
        self.write_all(&[0u8; 8][..padding])?;
        self.write_all(marker)
    }
}

struct Embedded {
    offset: i64,
    length: i64,
    content_type: ContentType,
}

/// A buffered read row: metadata plus where its signal went.
struct PendingRead {
    buf: RecordBuf,
    signal_rows: Vec<u64>,
    num_samples: u64,
}

struct SignalBatch {
    read_id: FixedSizeBinaryBuilder,
    signal: LargeBinaryBuilder,
    samples: UInt32Builder,
    rows: usize,
}

impl SignalBatch {
    fn new() -> Self {
        Self {
            read_id: FixedSizeBinaryBuilder::new(16),
            signal: LargeBinaryBuilder::new(),
            samples: UInt32Builder::new(),
            rows: 0,
        }
    }
}

enum State<W: Write> {
    Start(Counting<W>),
    Signal(FileWriter<Counting<W>>),
    Done,
}

/// Writes a POD5 file to any `Write`, without seeking.
///
/// Signal is streamed to the output as it is written. Read and run-info rows
/// are kept until [`finish`](Self::finish), which writes those tables and the
/// footer. Call `finish`: dropping the writer leaves an incomplete file.
pub struct Writer<W: Write> {
    state: State<W>,
    marker: [u8; 16],
    file_identifier: String,
    software: String,
    header: Option<Header>,
    acquisition_ids: HashSet<String>,
    read_ids: HashSet<ReadId>,
    reads: Vec<PendingRead>,
    signal: SignalBatch,
    signal_rows: u64,
    embedded: Vec<Embedded>,
}

impl<W: Write> Writer<W> {
    /// Creates a writer with a new file identifier.
    pub fn new(inner: W) -> Self {
        Self {
            state: State::Start(Counting { inner, position: 0 }),
            marker: *uuid::Uuid::new_v4().as_bytes(),
            file_identifier: uuid::Uuid::new_v4().to_string(),
            software: format!("somen-pod5 {}", env!("CARGO_PKG_VERSION")),
            header: None,
            acquisition_ids: HashSet::new(),
            read_ids: HashSet::new(),
            reads: Vec::new(),
            signal: SignalBatch::new(),
            signal_rows: 0,
            embedded: Vec::new(),
        }
    }

    /// Sets the `software` string recorded in the file.
    pub fn set_software(&mut self, software: impl Into<String>) {
        self.software = software.into();
    }

    /// Returns the file identifier this writer records.
    pub fn file_identifier(&self) -> &str {
        &self.file_identifier
    }

    /// Writes the header: run-info records and file framing.
    ///
    /// The header's own `file_identifier` and `software` are replaced by this
    /// writer's, since the output is a new file.
    pub fn write_header(&mut self, header: &Header) -> Result<(), WriteError> {
        let State::Start(_) = &self.state else {
            return Err(WriteError::HeaderAlreadyWritten);
        };
        for run_info in header.run_infos() {
            if !self.acquisition_ids.insert(run_info.acquisition_id.clone()) {
                return Err(WriteError::DuplicateAcquisitionId(
                    run_info.acquisition_id.clone(),
                ));
            }
        }
        self.header = Some(header.clone());

        let State::Start(mut out) = std::mem::replace(&mut self.state, State::Done) else {
            unreachable!("checked above");
        };
        out.write_all(&SIGNATURE)?;
        out.write_all(&self.marker)?;
        self.embedded.push(Embedded {
            offset: out.position as i64,
            length: 0,
            content_type: ContentType::SignalTable,
        });
        let mut writer = FileWriter::try_new(out, &signal_schema(&self.metadata()))?;
        add_footer_metadata(&mut writer, &self.metadata());
        self.state = State::Signal(writer);
        Ok(())
    }

    /// Writes a read with new signal, which is VBZ-compressed in chunks.
    pub fn write_record(&mut self, record: &RecordBuf, samples: &[i16]) -> Result<(), WriteError> {
        self.check_read(record)?;
        let mut pending = self.pending(record);
        for chunk in samples.chunks(SIGNAL_CHUNK_SIZE) {
            let encoded = vendor::encode(chunk);
            self.push_signal_row(&mut pending, record.read_id, &encoded, chunk.len() as u32)?;
        }
        self.reads.push(pending);
        Ok(())
    }

    /// Writes a read whose signal is copied from `source` without decoding.
    ///
    /// Every metadata field comes from `record`, so this is how metadata is
    /// edited: read a `RecordBuf`, change it, and copy the source signal.
    pub fn copy_record<R: ReferenceModel>(
        &mut self,
        record: &RecordBuf,
        source: &ReadRecord<R>,
    ) -> Result<(), WriteError> {
        self.check_read(record)?;
        let mut pending = self.pending(record);
        let mut chunks: Vec<(Vec<u8>, u32)> = Vec::new();
        source
            .for_each_raw_chunk(|data, samples| {
                let bytes = match data {
                    LargeData::VBZ(bytes) => bytes.to_vec(),
                    LargeData::Raw(raw) => vendor::encode(raw),
                };
                chunks.push((bytes, samples));
            })
            .map_err(WriteError::SourceSignal)?;
        for (bytes, samples) in chunks {
            self.push_signal_row(&mut pending, record.read_id, &bytes, samples)?;
        }
        self.reads.push(pending);
        Ok(())
    }

    /// Writes the run-info and read tables and the footer, and returns the
    /// output.
    pub fn finish(mut self) -> Result<W, WriteError> {
        if self.header.is_none() {
            return Err(WriteError::MissingHeader);
        }
        self.flush_signal_batch()?;
        let State::Signal(mut writer) = std::mem::replace(&mut self.state, State::Done) else {
            return Err(WriteError::MissingHeader);
        };
        writer.finish()?;
        let mut out = writer.into_inner()?;
        self.close_embedded(&out);
        out.end_section(&self.marker)?;

        let metadata = self.metadata();
        let header = self.header.take().expect("checked above");
        self.write_table(&mut out, ContentType::RunInfoTable, |out| {
            let batch = run_info_batch(header.run_infos(), &metadata)?;
            let mut writer = FileWriter::try_new(out, &batch.schema())?;
            add_footer_metadata(&mut writer, &metadata);
            writer.write(&batch)?;
            writer.finish()?;
            Ok(())
        })?;

        let reads = std::mem::take(&mut self.reads);
        self.write_table(&mut out, ContentType::ReadsTable, |out| {
            write_read_table(out, &reads, &metadata)
        })?;

        out.write_all(FOOTER_MAGIC)?;
        let footer = footer_builder::build(
            &self.file_identifier,
            &self.software,
            POD5_VERSION,
            &self
                .embedded
                .iter()
                .map(|e| (e.offset, e.length, Format::FeatherV2, e.content_type))
                .collect::<Vec<_>>(),
        );
        out.write_all(&footer)?;
        out.write_all(&(footer.len() as i64).to_le_bytes())?;
        out.write_all(&self.marker)?;
        out.write_all(&SIGNATURE)?;
        out.flush()?;
        Ok(out.inner)
    }

    fn metadata(&self) -> HashMap<String, String> {
        HashMap::from([
            (
                "MINKNOW:file_identifier".to_owned(),
                self.file_identifier.clone(),
            ),
            ("MINKNOW:software".to_owned(), self.software.clone()),
            ("MINKNOW:pod5_version".to_owned(), POD5_VERSION.to_owned()),
        ])
    }

    fn check_read(&mut self, record: &RecordBuf) -> Result<(), WriteError> {
        if self.header.is_none() {
            return Err(WriteError::MissingHeader);
        }
        if !self.acquisition_ids.contains(&record.run_info) {
            return Err(WriteError::UnknownRunInfo {
                read_id: record.read_id,
                acquisition_id: record.run_info.clone(),
            });
        }
        if let Some(end_reason) = &record.end_reason
            && !END_REASONS.contains(&end_reason.as_str())
        {
            return Err(WriteError::InvalidEndReason {
                read_id: record.read_id,
                end_reason: end_reason.clone(),
            });
        }
        if !self.read_ids.insert(record.read_id) {
            return Err(WriteError::DuplicateReadId(record.read_id));
        }
        Ok(())
    }

    fn pending(&self, record: &RecordBuf) -> PendingRead {
        PendingRead {
            buf: record.clone(),
            signal_rows: Vec::new(),
            num_samples: 0,
        }
    }

    fn push_signal_row(
        &mut self,
        pending: &mut PendingRead,
        read_id: ReadId,
        bytes: &[u8],
        samples: u32,
    ) -> Result<(), WriteError> {
        self.signal
            .read_id
            .append_value(read_id.0)
            .map_err(WriteError::Arrow)?;
        self.signal.signal.append_value(bytes);
        self.signal.samples.append_value(samples);
        self.signal.rows += 1;
        pending.signal_rows.push(self.signal_rows);
        pending.num_samples += u64::from(samples);
        self.signal_rows += 1;
        if self.signal.rows >= SIGNAL_BATCH_ROWS {
            self.flush_signal_batch()?;
        }
        Ok(())
    }

    fn flush_signal_batch(&mut self) -> Result<(), WriteError> {
        if self.signal.rows == 0 {
            return Ok(());
        }
        let State::Signal(writer) = &mut self.state else {
            return Err(WriteError::MissingHeader);
        };
        let mut batch = std::mem::replace(&mut self.signal, SignalBatch::new());
        let columns: Vec<ArrayRef> = vec![
            Arc::new(batch.read_id.finish()),
            Arc::new(batch.signal.finish()),
            Arc::new(batch.samples.finish()),
        ];
        let batch = RecordBatch::try_new(writer.schema().clone(), columns)?;
        writer.write(&batch)?;
        Ok(())
    }

    fn close_embedded(&mut self, out: &Counting<W>) {
        let last = self.embedded.last_mut().expect("table started");
        // Arrow's file writer already ends on an 8-byte boundary.
        last.length = out.position as i64 - last.offset;
    }

    fn write_table(
        &mut self,
        out: &mut Counting<W>,
        content_type: ContentType,
        write: impl FnOnce(&mut Counting<W>) -> Result<(), WriteError>,
    ) -> Result<(), WriteError> {
        self.embedded.push(Embedded {
            offset: out.position as i64,
            length: 0,
            content_type,
        });
        write(out)?;
        self.close_embedded(out);
        out.end_section(&self.marker)?;
        Ok(())
    }
}

/// POD5 readers take the table metadata from the Arrow file footer, so it is
/// written there as well as in the schema.
fn add_footer_metadata<W: Write>(writer: &mut FileWriter<W>, metadata: &HashMap<String, String>) {
    for (key, value) in metadata {
        writer.write_metadata(key, value);
    }
}

fn extension(name: &str) -> HashMap<String, String> {
    HashMap::from([
        ("ARROW:extension:name".to_owned(), name.to_owned()),
        ("ARROW:extension:metadata".to_owned(), String::new()),
    ])
}

fn uuid_field() -> Field {
    Field::new("read_id", DataType::FixedSizeBinary(16), true)
        .with_metadata(extension("minknow.uuid"))
}

fn dictionary_type() -> DataType {
    DataType::Dictionary(Box::new(DataType::Int16), Box::new(DataType::Utf8))
}

fn map_type() -> DataType {
    let entries = Field::new(
        "entries",
        DataType::Struct(
            vec![
                Field::new("key", DataType::Utf8, false),
                Field::new("value", DataType::Utf8, true),
            ]
            .into(),
        ),
        false,
    );
    DataType::Map(Arc::new(entries), false)
}

fn timestamp_type() -> DataType {
    DataType::Timestamp(TimeUnit::Millisecond, Some("UTC".into()))
}

fn signal_schema(metadata: &HashMap<String, String>) -> Arc<Schema> {
    Arc::new(
        Schema::new(vec![
            uuid_field(),
            Field::new("signal", DataType::LargeBinary, true)
                .with_metadata(extension("minknow.vbz")),
            Field::new("samples", DataType::UInt32, true),
        ])
        .with_metadata(metadata.clone()),
    )
}

fn run_info_schema(metadata: &HashMap<String, String>) -> Arc<Schema> {
    let text = |name: &str| Field::new(name, DataType::Utf8, true);
    Arc::new(
        Schema::new(vec![
            text("acquisition_id"),
            Field::new("acquisition_start_time", timestamp_type(), true),
            Field::new("adc_max", DataType::Int16, true),
            Field::new("adc_min", DataType::Int16, true),
            Field::new("context_tags", map_type(), true),
            text("experiment_name"),
            text("flow_cell_id"),
            text("flow_cell_product_code"),
            text("protocol_name"),
            text("protocol_run_id"),
            Field::new("protocol_start_time", timestamp_type(), true),
            text("sample_id"),
            Field::new("sample_rate", DataType::UInt16, true),
            text("sequencing_kit"),
            text("sequencer_position"),
            text("sequencer_position_type"),
            text("software"),
            text("system_name"),
            text("system_type"),
            Field::new("tracking_id", map_type(), true),
        ])
        .with_metadata(metadata.clone()),
    )
}

fn read_schema(metadata: &HashMap<String, String>) -> Arc<Schema> {
    let float = |name: &str| Field::new(name, DataType::Float32, true);
    Arc::new(
        Schema::new(vec![
            uuid_field(),
            Field::new(
                "signal",
                DataType::List(Arc::new(Field::new("item", DataType::UInt64, true))),
                true,
            ),
            Field::new("read_number", DataType::UInt32, true),
            Field::new("start", DataType::UInt64, true),
            float("median_before"),
            Field::new("num_minknow_events", DataType::UInt64, true),
            float("tracked_scaling_scale"),
            float("tracked_scaling_shift"),
            float("predicted_scaling_scale"),
            float("predicted_scaling_shift"),
            Field::new("num_reads_since_mux_change", DataType::UInt32, true),
            float("time_since_mux_change"),
            Field::new("num_samples", DataType::UInt64, true),
            Field::new("channel", DataType::UInt16, true),
            Field::new("well", DataType::UInt8, true),
            Field::new("pore_type", dictionary_type(), true),
            float("calibration_offset"),
            float("calibration_scale"),
            Field::new("end_reason", dictionary_type(), true),
            Field::new("end_reason_forced", DataType::Boolean, true),
            Field::new("run_info", dictionary_type(), true),
            float("open_pore_level"),
        ])
        .with_metadata(metadata.clone()),
    )
}

fn map_builder() -> MapBuilder<StringBuilder, StringBuilder> {
    MapBuilder::new(
        Some(MapFieldNames {
            entry: "entries".to_owned(),
            key: "key".to_owned(),
            value: "value".to_owned(),
        }),
        StringBuilder::new(),
        StringBuilder::new(),
    )
}

fn append_map(
    builder: &mut MapBuilder<StringBuilder, StringBuilder>,
    pairs: &[(String, String)],
) -> Result<(), ArrowError> {
    for (key, value) in pairs {
        builder.keys().append_value(key);
        builder.values().append_value(value);
    }
    builder.append(true)
}

fn run_info_batch(
    run_infos: &[run_info::RecordBuf],
    metadata: &HashMap<String, String>,
) -> Result<RecordBatch, WriteError> {
    let strings = |f: fn(&run_info::RecordBuf) -> Option<&str>| -> ArrayRef {
        Arc::new(run_infos.iter().map(f).collect::<StringArray>())
    };
    let times = |f: fn(&run_info::RecordBuf) -> i64| -> ArrayRef {
        let mut builder = TimestampMillisecondBuilder::new().with_timezone("UTC");
        for r in run_infos {
            builder.append_value(f(r));
        }
        Arc::new(builder.finish())
    };
    let mut context_tags = map_builder();
    let mut tracking_id = map_builder();
    let mut adc_max = Int16Builder::new();
    let mut adc_min = Int16Builder::new();
    let mut sample_rate = UInt16Builder::new();
    for r in run_infos {
        append_map(&mut context_tags, &r.context_tags)?;
        append_map(&mut tracking_id, &r.tracking_id)?;
        adc_max.append_value(r.adc_max);
        adc_min.append_value(r.adc_min);
        sample_rate.append_value(r.sample_rate);
    }
    let columns: Vec<ArrayRef> = vec![
        strings(|r| Some(&r.acquisition_id)),
        times(|r| r.acquisition_start_time),
        Arc::new(adc_max.finish()),
        Arc::new(adc_min.finish()),
        Arc::new(context_tags.finish()),
        strings(|r| r.experiment_name.as_deref()),
        strings(|r| Some(&r.flow_cell_id)),
        strings(|r| Some(&r.flow_cell_product_code)),
        strings(|r| r.protocol_name.as_deref()),
        strings(|r| Some(&r.protocol_run_id)),
        times(|r| r.protocol_start_time),
        strings(|r| r.sample_id.as_deref()),
        Arc::new(sample_rate.finish()),
        strings(|r| Some(&r.sequencing_kit)),
        strings(|r| Some(&r.sequencer_position)),
        strings(|r| r.sequencer_position_type.as_deref()),
        strings(|r| r.software.as_deref()),
        strings(|r| r.system_name.as_deref()),
        strings(|r| Some(&r.system_type)),
        Arc::new(tracking_id.finish()),
    ];
    Ok(RecordBatch::try_new(run_info_schema(metadata), columns)?)
}

/// A file-wide dictionary, so every batch shares the same values. Arrow IPC
/// files do not allow a dictionary to change between batches.
struct Dictionary {
    values: Vec<String>,
    positions: HashMap<String, i16>,
}

impl Dictionary {
    fn new<'a>(values: impl Iterator<Item = &'a str>) -> Result<Self, WriteError> {
        let mut dictionary = Self {
            values: Vec::new(),
            positions: HashMap::new(),
        };
        for value in values {
            if !dictionary.positions.contains_key(value) {
                let position = i16::try_from(dictionary.values.len())
                    .map_err(|_| WriteError::TooLarge("dictionary"))?;
                dictionary.positions.insert(value.to_owned(), position);
                dictionary.values.push(value.to_owned());
            }
        }
        Ok(dictionary)
    }

    fn array<'a>(&self, keys: impl Iterator<Item = Option<&'a str>>) -> ArrayRef {
        let keys: Int16Array = keys.map(|key| key.map(|key| self.positions[key])).collect();
        let values: ArrayRef = Arc::new(StringArray::from_iter_values(&self.values));
        Arc::new(DictionaryArray::<Int16Type>::try_new(keys, values).expect("keys in range"))
    }
}

fn write_read_table<W: Write>(
    out: &mut Counting<W>,
    reads: &[PendingRead],
    metadata: &HashMap<String, String>,
) -> Result<(), WriteError> {
    let pore_type = Dictionary::new(reads.iter().filter_map(|r| r.buf.pore_type.as_deref()))?;
    let end_reason = Dictionary::new(reads.iter().filter_map(|r| r.buf.end_reason.as_deref()))?;
    let run_info = Dictionary::new(reads.iter().map(|r| r.buf.run_info.as_str()))?;
    let schema = read_schema(metadata);
    let mut writer = FileWriter::try_new(out, &schema)?;
    add_footer_metadata(&mut writer, metadata);

    for chunk in reads.chunks(READ_BATCH_ROWS) {
        let mut read_id = FixedSizeBinaryBuilder::new(16);
        let mut signal = ListBuilder::new(UInt64Builder::new());
        let mut read_number = UInt32Builder::new();
        let mut start = UInt64Builder::new();
        let mut num_minknow_events = UInt64Builder::new();
        let mut num_reads_since_mux_change = UInt32Builder::new();
        let mut num_samples = UInt64Builder::new();
        let mut channel = UInt16Builder::new();
        let mut well = UInt8Builder::new();
        let mut end_reason_forced = BooleanBuilder::new();
        for read in chunk {
            let r = &read.buf;
            read_id.append_value(r.read_id.0)?;
            signal.values().append_slice(&read.signal_rows);
            signal.append(true);
            read_number.append_value(r.read_number);
            start.append_value(r.start);
            num_minknow_events.append_option(r.num_minknow_events);
            num_reads_since_mux_change.append_option(r.num_reads_since_mux_change);
            num_samples.append_value(read.num_samples);
            channel.append_value(r.channel);
            well.append_value(r.well);
            end_reason_forced.append_option(r.end_reason_forced);
        }
        let floats = |f: fn(&RecordBuf) -> Option<f32>| -> ArrayRef {
            let mut builder = Float32Builder::new();
            for read in chunk {
                builder.append_option(f(&read.buf));
            }
            Arc::new(builder.finish())
        };
        let columns: Vec<ArrayRef> = vec![
            Arc::new(read_id.finish()),
            Arc::new(signal.finish()),
            Arc::new(read_number.finish()),
            Arc::new(start.finish()),
            floats(|r| r.median_before),
            Arc::new(num_minknow_events.finish()),
            floats(|r| r.tracked_scaling_scale),
            floats(|r| r.tracked_scaling_shift),
            floats(|r| r.predicted_scaling_scale),
            floats(|r| r.predicted_scaling_shift),
            Arc::new(num_reads_since_mux_change.finish()),
            floats(|r| r.time_since_mux_change),
            Arc::new(num_samples.finish()),
            Arc::new(channel.finish()),
            Arc::new(well.finish()),
            pore_type.array(chunk.iter().map(|r| r.buf.pore_type.as_deref())),
            floats(|r| Some(r.calibration_offset)),
            floats(|r| Some(r.calibration_scale)),
            end_reason.array(chunk.iter().map(|r| r.buf.end_reason.as_deref())),
            Arc::new(end_reason_forced.finish()),
            run_info.array(chunk.iter().map(|r| Some(r.buf.run_info.as_str()))),
            floats(|r| r.open_pore_level),
        ];
        writer.write(&RecordBatch::try_new(schema.clone(), columns)?)?;
    }
    writer.finish()?;
    Ok(())
}
