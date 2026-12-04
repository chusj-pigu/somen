//! The slow5lib `.idx` index: read id to record location.
//!
//! slow5tools writes it next to the data file as `<file>.idx`
//! (`reads.blow5.idx`). Layout, from slow5lib `slow5_idx.c`, all integers
//! little-endian:
//!
//! | Bytes | Content |
//! | --- | --- |
//! | 9 | magic `SLOW5IDX\x01` |
//! | 3 | version, major minor patch (slow5lib writes 0.2.0) |
//! | to offset 64 | reserved, zero |
//! | per read | u16 id length, id, u64 offset, u64 size |
//! | 8 | end marker `XDI5WOLS` |
//!
//! For BLOW5 the offset is where the record's u64 length prefix starts and
//! the size includes that prefix. For SLOW5 text the entry covers the
//! record's line, newline included.
//!
//! [`Reader::build_index`](crate::io::Reader::build_index) builds an index by
//! scanning a file, and [`Reader::query`](crate::io::Reader::query) uses one
//! to fetch records by read id.
//!
//! ```no_run
//! use somen_slow5::{index, io::reader::Builder};
//!
//! let mut reader = Builder.build_from_path("reads.blow5")?;
//! let index = index::fs::read(index::path_for("reads.blow5"))?;
//! let mut query = reader.query(&index, ["read-a", "read-b"]);
//! for record in &mut query {
//!     println!("{}", record?.read_id());
//! }
//! eprintln!("not found: {:?}", query.missing());
//! # Ok::<_, Box<dyn std::error::Error>>(())
//! ```

use std::{
    collections::{HashMap, hash_map::Entry as MapEntry},
    error, fmt,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

/// Index magic, including slow5lib's format number.
pub const MAGIC: &[u8; 9] = b"SLOW5IDX\x01";
/// End-of-index marker.
pub const EOF: &[u8; 8] = b"XDI5WOLS";
/// Index version slow5lib 1.x and slow5tools 1.5 write.
pub const VERSION: [u8; 3] = [0, 2, 0];
/// Entries start at this offset.
pub const HEADER_LEN: usize = 64;

/// The location of one record in its data file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    read_id: String,
    offset: u64,
    size: u64,
}

impl Entry {
    /// Creates an entry.
    pub fn new(read_id: impl Into<String>, offset: u64, size: u64) -> Self {
        Self {
            read_id: read_id.into(),
            offset,
            size,
        }
    }

    /// The read id.
    pub fn read_id(&self) -> &str {
        &self.read_id
    }

    /// Byte offset of the record in the data file.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// Size of the record in bytes, including a BLOW5 length prefix or a
    /// SLOW5 newline.
    pub fn size(&self) -> u64 {
        self.size
    }
}

/// Read ids and record locations, in the order they were added (file order
/// for an index slow5tools or [`Reader::build_index`] wrote).
///
/// [`Reader::build_index`]: crate::io::Reader::build_index
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Index {
    version: [u8; 3],
    entries: Vec<Entry>,
    by_id: HashMap<String, usize>,
}

impl Default for Index {
    fn default() -> Self {
        Self::new()
    }
}

impl Index {
    /// An empty index with the current [`VERSION`].
    pub fn new() -> Self {
        Self {
            version: VERSION,
            entries: Vec::new(),
            by_id: HashMap::new(),
        }
    }

    /// Adds an entry. Read ids must be unique, as slow5lib requires.
    pub fn push(&mut self, entry: Entry) -> Result<(), IndexError> {
        match self.by_id.entry(entry.read_id.clone()) {
            MapEntry::Occupied(_) => Err(IndexError::DuplicateReadId(entry.read_id)),
            MapEntry::Vacant(slot) => {
                slot.insert(self.entries.len());
                self.entries.push(entry);
                Ok(())
            }
        }
    }

    /// The index format version, `[major, minor, patch]`.
    pub fn version(&self) -> [u8; 3] {
        self.version
    }

    /// The entries in order.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Looks up a read id.
    pub fn get(&self, read_id: &str) -> Option<&Entry> {
        self.by_id.get(read_id).map(|&i| &self.entries[i])
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the index has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Reads an index in the slow5lib format.
    pub fn read<R: Read>(reader: R) -> Result<Self, IndexError> {
        let mut reader = io::BufReader::new(reader);
        let mut head = [0u8; HEADER_LEN];
        read_exact(&mut reader, &mut head)?;
        if head[..MAGIC.len()] != MAGIC[..] {
            return Err(IndexError::BadMagic);
        }
        let version = [head[9], head[10], head[11]];
        if version[0] != VERSION[0] {
            return Err(IndexError::UnsupportedVersion(version));
        }
        let mut index = Self {
            version,
            ..Self::new()
        };
        let mut id = Vec::new();
        loop {
            // An entry starts with a u16 id length; the end marker shares
            // its first two bytes with that field.
            let mut len = [0u8; 2];
            read_exact(&mut reader, &mut len)?;
            if len == EOF[..2] {
                let mut rest = [0u8; 6];
                read_exact(&mut reader, &mut rest)?;
                if rest == EOF[2..] {
                    break;
                }
                // Not the marker: an id of length 0x4458 ("XD"), whose
                // first six bytes are already read.
                id.clear();
                id.extend_from_slice(&rest);
                id.resize(u16::from_le_bytes(len) as usize, 0);
                read_exact(&mut reader, &mut id[rest.len()..])?;
            } else {
                id.resize(u16::from_le_bytes(len) as usize, 0);
                read_exact(&mut reader, &mut id)?;
            }
            let mut location = [0u8; 16];
            read_exact(&mut reader, &mut location)?;
            let read_id = std::str::from_utf8(&id).map_err(|_| IndexError::ReadIdNotUtf8)?;
            index.push(Entry::new(
                read_id,
                u64::from_le_bytes(location[..8].try_into().expect("8 bytes")),
                u64::from_le_bytes(location[8..].try_into().expect("8 bytes")),
            ))?;
        }
        let mut extra = [0u8; 1];
        match reader.read(&mut extra) {
            Ok(0) => Ok(index),
            Ok(_) => Err(IndexError::TrailingData),
            Err(e) => Err(IndexError::Io(e)),
        }
    }

    /// Writes the index in the slow5lib format.
    pub fn write<W: Write>(&self, writer: W) -> Result<(), IndexError> {
        let mut writer = io::BufWriter::new(writer);
        let mut head = [0u8; HEADER_LEN];
        head[..MAGIC.len()].copy_from_slice(MAGIC);
        head[9..12].copy_from_slice(&self.version);
        writer.write_all(&head)?;
        for entry in &self.entries {
            let len = u16::try_from(entry.read_id.len()).map_err(|_| IndexError::ReadIdTooLong)?;
            writer.write_all(&len.to_le_bytes())?;
            writer.write_all(entry.read_id.as_bytes())?;
            writer.write_all(&entry.offset.to_le_bytes())?;
            writer.write_all(&entry.size.to_le_bytes())?;
        }
        writer.write_all(EOF)?;
        writer.flush()?;
        Ok(())
    }
}

/// The conventional index path for a data file: `<path>.idx`.
pub fn path_for(data: impl AsRef<Path>) -> PathBuf {
    let mut path = data.as_ref().as_os_str().to_owned();
    path.push(".idx");
    PathBuf::from(path)
}

/// Reading and writing index files by path.
pub mod fs {
    use std::{fs::File, path::Path};

    use super::{Index, IndexError};

    /// Reads the index at `path`.
    pub fn read(path: impl AsRef<Path>) -> Result<Index, IndexError> {
        Index::read(File::open(path)?)
    }

    /// Writes `index` to `path`, replacing any existing file.
    pub fn write(path: impl AsRef<Path>, index: &Index) -> Result<(), IndexError> {
        index.write(File::create(path)?)
    }
}

fn read_exact<R: Read>(reader: &mut R, buf: &mut [u8]) -> Result<(), IndexError> {
    reader.read_exact(buf).map_err(|e| match e.kind() {
        io::ErrorKind::UnexpectedEof => IndexError::Truncated,
        _ => IndexError::Io(e),
    })
}

/// Error reading, writing or using an index.
#[derive(Debug)]
#[non_exhaustive]
pub enum IndexError {
    /// The underlying reader or writer failed.
    Io(io::Error),
    /// The file does not start with `SLOW5IDX\x01`.
    BadMagic,
    /// The index major version is not 0.
    UnsupportedVersion([u8; 3]),
    /// The index ends before its `XDI5WOLS` marker.
    Truncated,
    /// Bytes follow the end marker.
    TrailingData,
    /// A read id is not UTF-8.
    ReadIdNotUtf8,
    /// A read id is longer than the format's u16 length allows.
    ReadIdTooLong,
    /// The same read id appears twice.
    DuplicateReadId(String),
    /// The record at an indexed location has a different read id, so the
    /// index does not belong to this file or is out of date.
    Stale {
        /// Read id the index gives for the location.
        expected: String,
        /// Read id found there.
        found: String,
    },
    /// An indexed location is past the end of the records.
    OutOfRange(String),
    /// The record at an indexed location has the expected read id but a
    /// different size, so the index is out of date.
    SizeMismatch {
        /// Read id.
        read_id: String,
        /// Size in the index.
        expected: u64,
        /// Size in the file.
        found: u64,
    },
}

impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(_) => f.write_str("I/O error"),
            Self::BadMagic => f.write_str("not a SLOW5 index (bad magic)"),
            Self::UnsupportedVersion([a, b, c]) => {
                write!(f, "unsupported SLOW5 index version {a}.{b}.{c}")
            }
            Self::Truncated => f.write_str("index is truncated (no XDI5WOLS end marker)"),
            Self::TrailingData => f.write_str("bytes after the index end marker"),
            Self::ReadIdNotUtf8 => f.write_str("read id in index is not UTF-8"),
            Self::ReadIdTooLong => f.write_str("read id longer than 65535 bytes"),
            Self::DuplicateReadId(id) => write!(f, "duplicate read id {id}"),
            Self::Stale { expected, found } => write!(
                f,
                "index does not match the file: expected read {expected}, found {found}"
            ),
            Self::OutOfRange(id) => write!(f, "indexed location of read {id} is past the end"),
            Self::SizeMismatch {
                read_id,
                expected,
                found,
            } => write!(
                f,
                "index does not match the file: read {read_id} is {found} bytes, index says {expected}"
            ),
        }
    }
}

impl error::Error for IndexError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for IndexError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<IndexError> for io::Error {
    fn from(e: IndexError) -> Self {
        match e {
            IndexError::Io(e) => e,
            IndexError::Truncated => io::Error::new(io::ErrorKind::UnexpectedEof, e),
            other => io::Error::new(io::ErrorKind::InvalidData, other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Index {
        let mut index = Index::new();
        index.push(Entry::new("a", 100, 10)).unwrap();
        index.push(Entry::new("read-two", 110, 2000)).unwrap();
        index
    }

    fn bytes(index: &Index) -> Vec<u8> {
        let mut out = Vec::new();
        index.write(&mut out).unwrap();
        out
    }

    #[test]
    fn round_trips() {
        let index = sample();
        let out = bytes(&index);
        assert_eq!(out.len(), 64 + (2 + 1 + 16) + (2 + 8 + 16) + 8);
        assert_eq!(Index::read(&out[..]).unwrap(), index);
        assert_eq!(index.get("read-two").unwrap().offset(), 110);
        assert!(index.get("missing").is_none());
    }

    #[test]
    fn every_truncation_is_an_error() {
        let out = bytes(&sample());
        for cut in 0..out.len() {
            assert!(Index::read(&out[..cut]).is_err(), "cut {cut}");
        }
    }

    #[test]
    fn rejects_bad_input() {
        let mut out = bytes(&sample());
        out.push(0);
        assert!(matches!(
            Index::read(&out[..]),
            Err(IndexError::TrailingData)
        ));
        let mut out = bytes(&sample());
        out[0] = b'X';
        assert!(matches!(Index::read(&out[..]), Err(IndexError::BadMagic)));
        let mut out = bytes(&sample());
        out[9] = 1;
        assert!(matches!(
            Index::read(&out[..]),
            Err(IndexError::UnsupportedVersion([1, 2, 0]))
        ));
        let mut index = sample();
        assert!(matches!(
            index.push(Entry::new("a", 0, 0)),
            Err(IndexError::DuplicateReadId(_))
        ));
    }

    #[test]
    fn id_whose_length_looks_like_the_end_marker() {
        // 0x4458 is "XD" little-endian.
        let id = "x".repeat(0x4458);
        let mut index = Index::new();
        index.push(Entry::new(id.clone(), 1, 2)).unwrap();
        index.push(Entry::new("y", 3, 4)).unwrap();
        let read = Index::read(&bytes(&index)[..]).unwrap();
        assert_eq!(read, index);
        assert_eq!(read.entries()[0].read_id(), id);
    }

    #[test]
    fn path_appends_idx() {
        assert_eq!(
            path_for("a/reads.blow5"),
            PathBuf::from("a/reads.blow5.idx")
        );
    }
}
