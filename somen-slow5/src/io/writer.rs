//! BLOW5 writer.
//!
//! [`Writer`] follows the noodles writer shape and somen-pod5 (ADR 0001,
//! sections 8 and 8a): write the header once, then records, then call
//! [`Writer::finish`], which writes the `5WOLB` end marker. Dropping a writer
//! without finishing leaves a file that readers report as truncated, so a
//! failed run never looks complete.
//!
//! ```no_run
//! use somen_slow5::{RecordBuf, RecordCompression, SignalCompression};
//! use somen_slow5::io::{reader, writer};
//!
//! let mut reader = reader::Builder.build_from_path("in.blow5")?;
//! let mut header = reader.header().clone();
//! header.read_groups_mut()[0].insert("sample_id", "S1");
//!
//! let mut writer = writer::Builder::default()
//!     .set_record_compression(RecordCompression::Zstd)
//!     .set_signal_compression(SignalCompression::SvbZd)
//!     .build_from_path("out.blow5")?;
//! writer.write_header(&header)?;
//! for result in reader.records() {
//!     let record = result?;
//!     let buf = RecordBuf::from(&record);
//!     writer.copy_record(&buf, &record)?; // signal copied, not re-encoded
//! }
//! writer.finish()?;
//! # Ok::<_, Box<dyn std::error::Error>>(())
//! ```
//!
//! Records are written straight through: memory use does not grow with the
//! file. Only `W: Write` is needed, so stdout and pipes work. The writer
//! also builds the `.idx` index of what it wrote ([`Writer::index`]).

use std::{
    collections::BTreeSet,
    error, fmt,
    fs::File,
    io::{self, BufWriter, Write},
    path::Path,
    sync::Arc,
};

use crate::{
    RecordCompression, SignalCompression,
    aux::{self, AuxError},
    codec::{self, CodecError},
    header::{BLOW5_EOF, BLOW5_MAGIC, Header, PRIMARY_FIELDS, Version},
    index::{Entry, Index, IndexError},
    record::{Record, RecordBuf, RecordError},
};

/// zlib level slow5lib uses (`Z_DEFAULT_COMPRESSION`).
const ZLIB_LEVEL: u32 = 6;
/// zstd level: slow5lib's `SLOW5_ZSTD_COMPRESS_LEVEL`. The frames still
/// differ in bytes from slow5tools 1.5.0, which bundles an older libzstd.
const ZSTD_LEVEL: i32 = 1;

/// Configures and opens a [`Writer`].
///
/// The default matches `slow5tools view`: zlib records and svb-zd signal.
#[derive(Clone, Copy, Debug)]
pub struct Builder {
    record_compression: RecordCompression,
    signal_compression: SignalCompression,
}

impl Default for Builder {
    fn default() -> Self {
        Self {
            record_compression: RecordCompression::Zlib,
            signal_compression: SignalCompression::SvbZd,
        }
    }
}

impl Builder {
    /// Sets the record compression.
    pub fn set_record_compression(mut self, compression: RecordCompression) -> Self {
        self.record_compression = compression;
        self
    }

    /// Sets the signal compression.
    pub fn set_signal_compression(mut self, compression: SignalCompression) -> Self {
        self.signal_compression = compression;
        self
    }

    /// Creates a writer over `inner`.
    pub fn build_from_writer<W: Write>(self, inner: W) -> Writer<W> {
        Writer {
            inner,
            record_compression: self.record_compression,
            signal_compression: self.signal_compression,
            header: None,
            record: Vec::new(),
            packed: Vec::new(),
            samples: Vec::new(),
            zlib: None,
            zstd: None,
            position: 0,
            index: Index::new(),
        }
    }

    /// Creates (or truncates) `path` and returns a buffered writer for it.
    pub fn build_from_path(
        self,
        path: impl AsRef<Path>,
    ) -> Result<Writer<BufWriter<File>>, WriteError> {
        let file = File::create(path).map_err(WriteError::Io)?;
        Ok(self.build_from_writer(BufWriter::with_capacity(1 << 20, file)))
    }
}

/// Writes a BLOW5 stream.
pub struct Writer<W> {
    inner: W,
    record_compression: RecordCompression,
    signal_compression: SignalCompression,
    header: Option<Arc<Header>>,
    /// Uncompressed record bytes.
    record: Vec<u8>,
    /// Compressed record bytes.
    packed: Vec<u8>,
    /// Decoded samples, when copying needs re-encoding.
    samples: Vec<i16>,
    zlib: Option<flate2::Compress>,
    zstd: Option<zstd::bulk::Compressor<'static>>,
    position: u64,
    index: Index,
}

impl<W: Write> Writer<W> {
    /// Writes the header. Must come first, once.
    ///
    /// The prefix's version and compression come from the writer, not from
    /// `header` (which may have been read from a file compressed
    /// differently). Attributes are written in sorted key order with `.`
    /// for groups that lack one, as slow5lib does.
    pub fn write_header(&mut self, header: &Header) -> Result<(), WriteError> {
        if self.header.is_some() {
            return Err(WriteError::HeaderWritten);
        }
        let text = header_text(header)?;
        let text_len = u32::try_from(text.len()).map_err(|_| WriteError::HeaderTooLarge)?;
        let groups =
            u32::try_from(header.read_groups().len()).map_err(|_| WriteError::HeaderTooLarge)?;
        let mut prefix = [0u8; 68];
        prefix[..6].copy_from_slice(BLOW5_MAGIC);
        let Version {
            major,
            minor,
            patch,
        } = Version::WRITE;
        prefix[6..9].copy_from_slice(&[major, minor, patch]);
        prefix[9] = self.record_compression.byte();
        prefix[10..14].copy_from_slice(&groups.to_le_bytes());
        prefix[14] = self.signal_compression.byte();
        prefix[64..68].copy_from_slice(&text_len.to_le_bytes());
        self.inner.write_all(&prefix)?;
        self.inner.write_all(text.as_bytes())?;
        self.position = (prefix.len() + text.len()) as u64;
        self.header = Some(Arc::new(header.clone()));
        Ok(())
    }

    /// Writes a record with metadata from `record` and `samples` as its
    /// signal, encoded with the writer's signal compression.
    pub fn write_record(&mut self, record: &RecordBuf, samples: &[i16]) -> Result<(), WriteError> {
        let compression = self.signal_compression;
        self.encode(record, |out| {
            Ok(codec::encode_signal(compression, samples, out))
        })
    }

    /// Writes a record with metadata from `record` and the signal of
    /// `source`. When `source` is a BLOW5 record with the writer's signal
    /// compression, its encoded signal is copied without decoding;
    /// otherwise it is decoded and re-encoded.
    pub fn copy_record(&mut self, record: &RecordBuf, source: &Record) -> Result<(), WriteError> {
        let compression = self.signal_compression;
        match source.encoded_signal() {
            Some((c, payload)) if c == compression => self.encode(record, |out| {
                out.extend_from_slice(payload);
                Ok(if c == SignalCompression::None {
                    (payload.len() / 2) as u64
                } else {
                    payload.len() as u64
                })
            }),
            _ => {
                let mut samples = std::mem::take(&mut self.samples);
                samples.clear();
                let result = source
                    .read_signal(&mut samples)
                    .map_err(WriteError::Record)
                    .and_then(|()| {
                        self.encode(record, |out| {
                            Ok(codec::encode_signal(compression, &samples, out))
                        })
                    });
                self.samples = samples;
                result
            }
        }
    }

    /// The index of the records written so far, as `slow5tools index`
    /// would build it for the finished file.
    pub fn index(&self) -> &Index {
        &self.index
    }

    /// Writes the end marker, flushes, and returns the inner writer.
    pub fn finish(mut self) -> Result<W, WriteError> {
        if self.header.is_none() {
            return Err(WriteError::NoHeader);
        }
        self.inner.write_all(BLOW5_EOF)?;
        self.inner.flush()?;
        Ok(self.inner)
    }

    /// Builds the uncompressed record, with the signal payload and its
    /// `len_raw_signal` from `signal`, then compresses and writes it.
    fn encode(
        &mut self,
        record: &RecordBuf,
        signal: impl FnOnce(&mut Vec<u8>) -> Result<u64, WriteError>,
    ) -> Result<(), WriteError> {
        let header = self.header.as_ref().ok_or(WriteError::NoHeader)?;
        let fields = header.aux_fields();
        if record.aux.len() != fields.len() {
            return Err(WriteError::AuxCount {
                read_id: record.read_id.clone(),
                expected: fields.len(),
                actual: record.aux.len(),
            });
        }
        if record.read_group as usize >= header.read_groups().len() {
            return Err(WriteError::ReadGroup {
                read_id: record.read_id.clone(),
                read_group: record.read_group,
            });
        }
        let id_len = u16::try_from(record.read_id.len())
            .map_err(|_| WriteError::Index(IndexError::ReadIdTooLong))?;
        if record.read_id.is_empty() || record.read_id.contains(['\t', '\n']) {
            return Err(WriteError::BadReadId(record.read_id.clone()));
        }

        let buf = &mut self.record;
        buf.clear();
        buf.extend_from_slice(&id_len.to_le_bytes());
        buf.extend_from_slice(record.read_id.as_bytes());
        buf.extend_from_slice(&record.read_group.to_le_bytes());
        for v in [
            record.digitisation,
            record.offset,
            record.range,
            record.sampling_rate,
        ] {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        let len_at = buf.len();
        buf.extend_from_slice(&[0; 8]);
        let len_raw_signal = signal(buf)?;
        buf[len_at..len_at + 8].copy_from_slice(&len_raw_signal.to_le_bytes());
        for (field, value) in fields.iter().zip(&record.aux) {
            aux::write_binary(field, value, buf).map_err(|e| WriteError::Aux {
                read_id: record.read_id.clone(),
                source: e,
            })?;
        }

        let stored: &[u8] = match self.record_compression {
            RecordCompression::None => &self.record,
            RecordCompression::Zlib => {
                let z = self.zlib.get_or_insert_with(|| {
                    flate2::Compress::new(flate2::Compression::new(ZLIB_LEVEL), true)
                });
                z.reset();
                self.packed.clear();
                self.packed.reserve(self.record.len() / 2 + 64);
                loop {
                    let consumed = z.total_in() as usize;
                    let status = z
                        .compress_vec(
                            &self.record[consumed..],
                            &mut self.packed,
                            flate2::FlushCompress::Finish,
                        )
                        .map_err(|e| WriteError::Io(io::Error::other(e)))?;
                    if status == flate2::Status::StreamEnd {
                        break;
                    }
                    self.packed.reserve(self.packed.capacity().max(4096));
                }
                &self.packed
            }
            RecordCompression::Zstd => {
                let z = match &mut self.zstd {
                    Some(z) => z,
                    None => self
                        .zstd
                        .insert(zstd::bulk::Compressor::new(ZSTD_LEVEL).map_err(WriteError::Io)?),
                };
                self.packed.clear();
                self.packed
                    .reserve(zstd::zstd_safe::compress_bound(self.record.len()));
                z.compress_to_buffer(&self.record, &mut self.packed)
                    .map_err(WriteError::Io)?;
                &self.packed
            }
        };
        let size = 8 + stored.len() as u64;
        self.index
            .push(Entry::new(record.read_id.as_str(), self.position, size))?;
        self.inner.write_all(&(stored.len() as u64).to_le_bytes())?;
        self.inner.write_all(stored)?;
        self.position += size;
        Ok(())
    }
}

/// The BLOW5 header text: `@` attribute lines in sorted key order, then the
/// `#` types and `#` names lines, each ending in a newline.
fn header_text(header: &Header) -> Result<String, WriteError> {
    let groups = header.read_groups();
    let keys: BTreeSet<&str> = groups
        .iter()
        .flat_map(|g| g.attributes().map(|(k, _)| k))
        .collect();
    let bad = |text: &str| text.is_empty() || text.contains(['\t', '\n', '\r']);
    let mut text = String::new();
    for key in keys {
        if bad(key) || key.starts_with(['@', '#']) {
            return Err(WriteError::BadAttribute(key.to_owned()));
        }
        text.push('@');
        text.push_str(key);
        for group in groups {
            text.push('\t');
            match group.get(key) {
                Some(value) if bad(value) || value == "." => {
                    return Err(WriteError::BadAttribute(format!("{key}={value}")));
                }
                Some(value) => text.push_str(value),
                None => text.push('.'),
            }
        }
        text.push('\n');
    }
    let fields = header.aux_fields();
    let mut names = BTreeSet::new();
    for field in fields {
        if bad(&field.name)
            || PRIMARY_FIELDS.iter().any(|(n, _)| *n == field.name)
            || !names.insert(field.name.as_str())
        {
            return Err(WriteError::BadAttribute(field.name.clone()));
        }
    }
    text.push('#');
    let types = PRIMARY_FIELDS
        .iter()
        .map(|(_, ty)| (*ty).to_owned())
        .chain(fields.iter().map(|f| f.ty.to_string()));
    text.push_str(&types.collect::<Vec<_>>().join("\t"));
    text.push_str("\n#");
    let names = PRIMARY_FIELDS
        .iter()
        .map(|(name, _)| *name)
        .chain(fields.iter().map(|f| f.name.as_str()));
    text.push_str(&names.collect::<Vec<_>>().join("\t"));
    text.push('\n');
    Ok(text)
}

/// Error writing a BLOW5 file.
#[derive(Debug)]
#[non_exhaustive]
pub enum WriteError {
    /// The underlying writer failed.
    Io(io::Error),
    /// A record or `finish` came before [`Writer::write_header`].
    NoHeader,
    /// [`Writer::write_header`] was called twice.
    HeaderWritten,
    /// The header text or read group count does not fit the format.
    HeaderTooLarge,
    /// An attribute or auxiliary field name or value is empty or contains
    /// a tab or newline, an attribute value is `.` (which means missing),
    /// or an auxiliary field repeats a name.
    BadAttribute(String),
    /// A read id is empty or contains a tab or newline.
    BadReadId(String),
    /// A record's `read_group` is not a header read group.
    ReadGroup {
        /// Read id.
        read_id: String,
        /// The out-of-range group.
        read_group: u32,
    },
    /// A record has a different number of auxiliary values than the header
    /// declares fields.
    AuxCount {
        /// Read id.
        read_id: String,
        /// Fields in the header.
        expected: usize,
        /// Values in the record.
        actual: usize,
    },
    /// An auxiliary value does not fit its field.
    Aux {
        /// Read id.
        read_id: String,
        /// The problem.
        source: AuxError,
    },
    /// Decoding a source record's signal failed.
    Record(RecordError),
    /// A read id repeats or is too long for the index.
    Index(IndexError),
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(_) => f.write_str("I/O error"),
            Self::NoHeader => f.write_str("the header must be written first"),
            Self::HeaderWritten => f.write_str("the header was already written"),
            Self::HeaderTooLarge => f.write_str("header too large for BLOW5"),
            Self::BadAttribute(what) => write!(f, "invalid header attribute or field {what:?}"),
            Self::BadReadId(id) => write!(f, "invalid read id {id:?}"),
            Self::ReadGroup {
                read_id,
                read_group,
            } => write!(
                f,
                "read {read_id}: no read group {read_group} in the header"
            ),
            Self::AuxCount {
                read_id,
                expected,
                actual,
            } => write!(
                f,
                "read {read_id}: {actual} auxiliary values for {expected} header fields"
            ),
            Self::Aux { read_id, .. } => write!(f, "read {read_id}: invalid auxiliary value"),
            Self::Record(_) => f.write_str("cannot decode the source record's signal"),
            Self::Index(e) => write!(f, "{e}"),
        }
    }
}

impl error::Error for WriteError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Aux { source, .. } => Some(source),
            Self::Record(e) => Some(e),
            Self::Index(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for WriteError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<IndexError> for WriteError {
    fn from(e: IndexError) -> Self {
        Self::Index(e)
    }
}

impl From<CodecError> for WriteError {
    fn from(e: CodecError) -> Self {
        Self::Record(RecordError::Codec(e))
    }
}

impl From<WriteError> for io::Error {
    fn from(e: WriteError) -> Self {
        match e {
            WriteError::Io(e) => e,
            other => io::Error::new(io::ErrorKind::InvalidInput, other),
        }
    }
}
