//! SLOW5 and BLOW5 reader.
//!
//! [`Reader`] follows the noodles reader shape: construct it over any
//! [`BufRead`], read the header once, then call [`Reader::read_record`] with
//! a reusable [`Record`] or iterate [`Reader::records`]. [`Builder`] opens a
//! path and detects BLOW5 versus SLOW5 from the first bytes.
//!
//! With a seekable stream, [`Reader::query`] fetches records by read id
//! through an [`Index`], which [`Reader::build_index`] builds or
//! [`crate::index::fs::read`] loads from a slow5tools `.idx`.

use std::{
    error, fmt,
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
    sync::Arc,
};

use crate::{
    codec::{self, CodecError},
    header::{BLOW5_EOF, BLOW5_MAGIC, BLOW5_PREFIX_LEN, Header, HeaderError, Prefix},
    index::{Entry, Index, IndexError},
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
    header: Arc<Header>,
    stored: Vec<u8>,
    prefix: Vec<u8>,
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
            inner,
            header: Arc::new(header),
            stored: Vec::new(),
            prefix: Vec::new(),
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

    /// Builds an index of the remaining records by reading them, without
    /// decoding signal. Called on a new reader, it indexes the whole file
    /// with the same entries `slow5tools index` writes.
    ///
    /// Only read ids are decoded. zlib records are inflated just far enough
    /// to reach the id.
    pub fn build_index(&mut self) -> Result<Index, ReadError> {
        let mut index = Index::new();
        let mut id = String::new();
        loop {
            let offset = self.position;
            let used = self.read_id(&mut id)?;
            if used == 0 {
                return Ok(index);
            }
            index.push(Entry::new(id.as_str(), offset, used as u64))?;
        }
    }

    /// Reads the next record's id only, like [`Reader::read_record`].
    fn read_id(&mut self, id: &mut String) -> Result<usize, ReadError> {
        if self.done {
            return Ok(0);
        }
        id.clear();
        let used = if self.header.prefix().binary {
            let Some(len) = self.read_stored()? else {
                return Ok(0);
            };
            let compression = self.header.prefix().record_compression;
            // Read ids are short; 64 bytes covers a UUID and its length.
            codec::decompress_record_prefix(compression, &self.stored, 64, &mut self.prefix)?;
            let id_len = match self.prefix.get(..2) {
                Some(b) => u16::from_le_bytes([b[0], b[1]]) as usize,
                None => return Err(RecordError::Truncated("read_id").into()),
            };
            if self.prefix.len() < 2 + id_len {
                codec::decompress_record_prefix(
                    compression,
                    &self.stored,
                    2 + id_len,
                    &mut self.prefix,
                )?;
            }
            let bytes = self
                .prefix
                .get(2..2 + id_len)
                .ok_or(RecordError::Truncated("read_id"))?;
            id.push_str(std::str::from_utf8(bytes).map_err(|_| RecordError::ReadIdNotUtf8)?);
            8 + len
        } else {
            self.line.clear();
            let used = self
                .inner
                .read_line(&mut self.line)
                .map_err(ReadError::Io)?;
            if used == 0 {
                self.done = true;
                return Ok(0);
            }
            id.push_str(self.line.split(['\t', '\n']).next().unwrap_or_default());
            used
        };
        self.position += used as u64;
        Ok(used)
    }

    fn read_binary_record(&mut self, record: &mut Record) -> Result<usize, ReadError> {
        let Some(len) = self.read_stored()? else {
            return Ok(0);
        };
        let compression = self.header.prefix().record_compression;
        let buf = record.buf_mut();
        if compression == crate::RecordCompression::None {
            std::mem::swap(buf, &mut self.stored);
        } else {
            codec::decompress_record(compression, &self.stored, buf)?;
        }
        record.parse_binary(&self.header, self.header.prefix().signal_compression)?;
        Ok(8 + len)
    }

    /// Reads the next BLOW5 record's stored bytes into `self.stored` and
    /// returns their length, or `None` at the end marker.
    fn read_stored(&mut self) -> Result<Option<usize>, ReadError> {
        let mut size = [0u8; 8];
        let got = read_up_to(&mut self.inner, &mut size[..BLOW5_EOF.len()])?;
        if got < BLOW5_EOF.len() {
            return Err(ReadError::MissingEof);
        }
        if size[..BLOW5_EOF.len()] == BLOW5_EOF[..] {
            self.done = true;
            return Ok(None);
        }
        self.inner
            .read_exact(&mut size[BLOW5_EOF.len()..])
            .map_err(truncated)?;
        let len = usize::try_from(u64::from_le_bytes(size)).map_err(|_| ReadError::MissingEof)?;
        read_len(&mut self.inner, len, &mut self.stored)?;
        Ok(Some(len))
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
        record.parse_text(line, &self.header)?;
        Ok(used)
    }
}

impl<R: BufRead + Seek> Reader<R> {
    /// Returns the records with the given read ids, in file order, as
    /// somen-pod5's `Reader::query` does.
    ///
    /// Duplicate ids are returned once. Ids not in `index` are reported by
    /// [`Query::missing`]. Each record's id is checked against the index, so
    /// an index from another file gives [`IndexError::Stale`] rather than
    /// wrong records. The query moves the reader: afterwards
    /// [`Reader::read_record`] continues after the last record returned.
    pub fn query<I>(&mut self, index: &Index, ids: I) -> Query<'_, R>
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        let mut found = Vec::new();
        let mut missing = Vec::new();
        for id in ids {
            let id = id.as_ref();
            match index.get(id) {
                Some(entry) => {
                    found.push((entry.offset(), entry.size(), entry.read_id().to_owned()))
                }
                None => missing.push(id.to_owned()),
            }
        }
        found.sort_unstable();
        found.dedup();
        missing.sort_unstable();
        missing.dedup();
        Query {
            reader: self,
            entries: found.into_iter(),
            missing,
        }
    }

    /// Reads the record at `offset` (from an index entry) into `record`.
    fn read_record_at(&mut self, offset: u64, record: &mut Record) -> Result<usize, ReadError> {
        if offset != self.position {
            self.inner
                .seek(SeekFrom::Start(offset))
                .map_err(ReadError::Io)?;
            self.position = offset;
        }
        self.done = false;
        self.read_record(record)
    }
}

/// Records selected by read id, from [`Reader::query`].
pub struct Query<'r, R> {
    reader: &'r mut Reader<R>,
    entries: std::vec::IntoIter<(u64, u64, String)>,
    missing: Vec<String>,
}

impl<R> Query<'_, R> {
    /// The requested ids that are not in the index, sorted.
    pub fn missing(&self) -> &[String] {
        &self.missing
    }
}

impl<R: BufRead + Seek> Iterator for Query<'_, R> {
    type Item = Result<Record, ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        let (offset, size, id) = self.entries.next()?;
        let mut record = Record::default();
        let result = match self.reader.read_record_at(offset, &mut record) {
            Ok(0) => Err(IndexError::OutOfRange(id).into()),
            Ok(_) if record.read_id() != id => Err(IndexError::Stale {
                expected: id,
                found: record.read_id().to_owned(),
            }
            .into()),
            Ok(used) if used as u64 != size => Err(IndexError::SizeMismatch {
                read_id: id,
                expected: size,
                found: used as u64,
            }
            .into()),
            Ok(_) => Ok(record),
            Err(e) => Err(e),
        };
        if result.is_err() {
            // Like `Records`, stop after the first error.
            self.entries = Vec::new().into_iter();
        }
        Some(result)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.entries.len()))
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

/// Reads exactly `len` bytes into `buf`, replacing its contents.
///
/// `len` comes from the file, so memory grows with the bytes actually
/// read rather than being reserved up front: a corrupt length, or a query
/// through an index for another file, fails at the end of the data instead
/// of attempting a huge allocation.
fn read_len<R: Read>(inner: &mut R, len: usize, buf: &mut Vec<u8>) -> Result<(), ReadError> {
    const UPFRONT: usize = 64 << 20;
    buf.clear();
    buf.reserve(len.min(UPFRONT));
    inner
        .by_ref()
        .take(len as u64)
        .read_to_end(buf)
        .map_err(ReadError::Io)?;
    if buf.len() < len {
        return Err(ReadError::MissingEof);
    }
    Ok(())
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
    /// Building or using an index failed.
    Index(IndexError),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(_) => f.write_str("I/O error"),
            Self::Header(_) => f.write_str("invalid header"),
            Self::Record(_) => f.write_str("invalid record"),
            Self::MissingEof => f.write_str("file is truncated (no 5WOLB end marker)"),
            Self::Index(_) => f.write_str("index error"),
        }
    }
}

impl error::Error for ReadError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Header(e) => Some(e),
            Self::Record(e) => Some(e),
            Self::Index(e) => Some(e),
            Self::MissingEof => None,
        }
    }
}

impl From<HeaderError> for ReadError {
    fn from(e: HeaderError) -> Self {
        Self::Header(e)
    }
}

impl From<IndexError> for ReadError {
    fn from(e: IndexError) -> Self {
        Self::Index(e)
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
