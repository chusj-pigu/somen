//! SLOW5 and BLOW5 reader.
//!
//! [`Reader`] follows the noodles reader shape: construct it over any
//! [`BufRead`], read the header once, then call [`Reader::read_record`] with
//! a reusable [`Record`] or iterate [`Reader::records`]. [`Builder`] opens a
//! path and detects BLOW5 versus SLOW5 from the first bytes.

use std::{
    error, fmt,
    fs::File,
    io::{self, BufRead, BufReader, Read},
    path::Path,
    sync::Arc,
};

use crate::{
    aux::AuxField,
    codec::{self, CodecError},
    header::{BLOW5_EOF, BLOW5_MAGIC, BLOW5_PREFIX_LEN, Header, HeaderError, Prefix},
    record::{Record, RecordError},
};

/// Opens SLOW5 and BLOW5 files.
#[derive(Clone, Copy, Debug, Default)]
pub struct Builder;

impl Builder {
    /// Opens `path` and reads its header. The format is detected from the
    /// content, not the extension.
    pub fn build_from_path(
        self,
        path: impl AsRef<Path>,
    ) -> Result<Reader<BufReader<File>>, ReadError> {
        let file = File::open(path.as_ref()).map_err(ReadError::Io)?;
        Reader::new(BufReader::with_capacity(1 << 16, file))
    }
}

/// Reads records from a SLOW5 or BLOW5 stream.
pub struct Reader<R> {
    inner: R,
    header: Header,
    schema: Arc<[AuxField]>,
    stored: Vec<u8>,
    line: String,
    position: u64,
    done: bool,
}

impl<R: BufRead> Reader<R> {
    /// Reads the header from `inner` and returns a reader positioned at the
    /// first record.
    pub fn new(mut inner: R) -> Result<Self, ReadError> {
        let first = inner.fill_buf().map_err(ReadError::Io)?;
        let (header, position) = if first.starts_with(BLOW5_MAGIC) {
            read_blow5_header(&mut inner)?
        } else if first.starts_with(b"#slow5_version") {
            read_slow5_header(&mut inner)?
        } else {
            return Err(ReadError::Header(HeaderError::NotSlow5));
        };
        Ok(Self {
            schema: header.aux_shared(),
            inner,
            header,
            stored: Vec::new(),
            line: String::new(),
            position,
            done: false,
        })
    }

    /// The file header.
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Byte offset of the next record in the file. For BLOW5 this is where
    /// its length prefix starts, as in a slow5lib `.idx`.
    pub fn position(&self) -> u64 {
        self.position
    }

    /// Reads the next record into `record`, reusing its buffers.
    ///
    /// Returns the number of bytes consumed from the file, or 0 at the end.
    /// A BLOW5 file that ends without its `5WOLB` marker is an error, not a
    /// short read.
    pub fn read_record(&mut self, record: &mut Record) -> Result<usize, ReadError> {
        if self.done {
            return Ok(0);
        }
        let used = if self.header.prefix().binary {
            self.read_binary_record(record)?
        } else {
            self.read_text_record(record)?
        };
        self.position += used as u64;
        Ok(used)
    }

    /// Iterates the remaining records in file order.
    pub fn records(&mut self) -> Records<'_, R> {
        Records { reader: self }
    }

    fn read_binary_record(&mut self, record: &mut Record) -> Result<usize, ReadError> {
        let mut size = [0u8; 8];
        let got = read_up_to(&mut self.inner, &mut size[..BLOW5_EOF.len()])?;
        if got < BLOW5_EOF.len() {
            return Err(ReadError::MissingEof);
        }
        if size[..BLOW5_EOF.len()] == BLOW5_EOF[..] {
            self.done = true;
            return Ok(0);
        }
        self.inner
            .read_exact(&mut size[BLOW5_EOF.len()..])
            .map_err(truncated)?;
        let len = usize::try_from(u64::from_le_bytes(size)).map_err(|_| ReadError::MissingEof)?;
        let compression = self.header.prefix().record_compression;
        let buf = record.buf_mut();
        if compression == crate::RecordCompression::None {
            buf.resize(len, 0);
            self.inner.read_exact(buf).map_err(truncated)?;
        } else {
            self.stored.resize(len, 0);
            self.inner.read_exact(&mut self.stored).map_err(truncated)?;
            codec::decompress_record(compression, &self.stored, buf)?;
        }
        record.parse_binary(&self.schema, self.header.prefix().signal_compression)?;
        Ok(8 + len)
    }

    fn read_text_record(&mut self, record: &mut Record) -> Result<usize, ReadError> {
        self.line.clear();
        let used = self
            .inner
            .read_line(&mut self.line)
            .map_err(ReadError::Io)?;
        if used == 0 {
            self.done = true;
            return Ok(0);
        }
        let line = self.line.strip_suffix('\n').unwrap_or(&self.line);
        record.parse_text(line, &self.schema)?;
        Ok(used)
    }
}

/// Iterator over records, from [`Reader::records`].
pub struct Records<'r, R> {
    reader: &'r mut Reader<R>,
}

impl<R: BufRead> Iterator for Records<'_, R> {
    type Item = Result<Record, ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut record = Record::default();
        match self.reader.read_record(&mut record) {
            Ok(0) => None,
            Ok(_) => Some(Ok(record)),
            Err(e) => {
                self.reader.done = true;
                Some(Err(e))
            }
        }
    }
}

fn read_blow5_header<R: BufRead>(inner: &mut R) -> Result<(Header, u64), ReadError> {
    let mut prefix_bytes = [0u8; BLOW5_PREFIX_LEN];
    inner
        .read_exact(&mut prefix_bytes)
        .map_err(|e| match e.kind() {
            io::ErrorKind::UnexpectedEof => ReadError::Header(HeaderError::Truncated),
            _ => ReadError::Io(e),
        })?;
    let prefix = Prefix::parse(&prefix_bytes)?;
    let text_len = prefix.header_text_len.unwrap_or(0) as usize;
    let mut text = vec![0u8; text_len];
    inner.read_exact(&mut text).map_err(|e| match e.kind() {
        io::ErrorKind::UnexpectedEof => ReadError::Header(HeaderError::Truncated),
        _ => ReadError::Io(e),
    })?;
    let text = String::from_utf8(text).map_err(|_| HeaderError::NotUtf8)?;
    let header = Header::parse(prefix, &text)?;
    Ok((header, (BLOW5_PREFIX_LEN + text_len) as u64))
}

fn read_slow5_header<R: BufRead>(inner: &mut R) -> Result<(Header, u64), ReadError> {
    let mut consumed = 0u64;
    let mut read_line = |line: &mut String| -> Result<(), ReadError> {
        let n = inner.read_line(line).map_err(ReadError::Io)?;
        if n == 0 {
            return Err(ReadError::Header(HeaderError::Truncated));
        }
        consumed += n as u64;
        Ok(())
    };
    let mut first = String::new();
    read_line(&mut first)?;
    read_line(&mut first)?;
    let prefix = Prefix::parse(first.as_bytes())?;
    let mut text = String::new();
    loop {
        let start = text.len();
        read_line(&mut text)?;
        if text[start..].starts_with("#read_id") {
            break;
        }
        if !text[start..].starts_with(['#', '@']) {
            return Err(ReadError::Header(HeaderError::MissingField("#read_id")));
        }
    }
    Ok((Header::parse(prefix, &text)?, consumed))
}

/// Fills `buf` as far as the stream allows, returning the bytes read.
fn read_up_to<R: Read>(inner: &mut R, buf: &mut [u8]) -> Result<usize, ReadError> {
    let mut filled = 0;
    while filled < buf.len() {
        match inner.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(ReadError::Io(e)),
        }
    }
    Ok(filled)
}

fn truncated(e: io::Error) -> ReadError {
    match e.kind() {
        io::ErrorKind::UnexpectedEof => ReadError::MissingEof,
        _ => ReadError::Io(e),
    }
}

/// Error reading a SLOW5 or BLOW5 file.
#[derive(Debug)]
#[non_exhaustive]
pub enum ReadError {
    /// The underlying reader failed.
    Io(io::Error),
    /// The header is invalid.
    Header(HeaderError),
    /// A record is invalid.
    Record(RecordError),
    /// The BLOW5 file ends without its `5WOLB` end marker, so it is
    /// truncated.
    MissingEof,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(_) => f.write_str("I/O error"),
            Self::Header(_) => f.write_str("invalid header"),
            Self::Record(_) => f.write_str("invalid record"),
            Self::MissingEof => f.write_str("file is truncated (no 5WOLB end marker)"),
        }
    }
}

impl error::Error for ReadError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Header(e) => Some(e),
            Self::Record(e) => Some(e),
            Self::MissingEof => None,
        }
    }
}

impl From<HeaderError> for ReadError {
    fn from(e: HeaderError) -> Self {
        Self::Header(e)
    }
}

impl From<RecordError> for ReadError {
    fn from(e: RecordError) -> Self {
        Self::Record(e)
    }
}

impl From<CodecError> for ReadError {
    fn from(e: CodecError) -> Self {
        Self::Record(RecordError::Codec(e))
    }
}

impl From<ReadError> for io::Error {
    fn from(e: ReadError) -> Self {
        match e {
            ReadError::Io(e) => e,
            ReadError::MissingEof => io::Error::new(io::ErrorKind::UnexpectedEof, e),
            other => io::Error::new(io::ErrorKind::InvalidData, other),
        }
    }
}
