//! Read-id lookup: the POD5 analogue of a noodles index and `query`.

use std::{
    collections::HashMap,
    error::Error as StdError,
    fmt::{self, Display, Formatter},
    str::FromStr,
};

use crate::{
    file::{FileRowIndex, table::TableAccessError},
    io::reader::ConcurrencyMode,
    record::iter::ReadTableIter,
};

use super::Record;

/// A read id: the 16 bytes of a UUID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ReadId(pub [u8; 16]);

impl Display for ReadId {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        for (i, byte) in self.0.iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                f.write_str("-")?;
            }
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

/// An error returned when a string is not a hyphenated or plain hex UUID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseReadIdError(String);

impl Display for ParseReadIdError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "invalid read id: {:?}", self.0)
    }
}

impl StdError for ParseReadIdError {}

impl FromStr for ReadId {
    type Err = ParseReadIdError;

    /// Parses `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx` or 32 hex digits.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = || ParseReadIdError(text.to_owned());
        let trimmed = text.trim();
        let hex: Vec<u8> = match trimmed.len() {
            36 => {
                let bytes = trimmed.as_bytes();
                if [8, 13, 18, 23].iter().any(|&i| bytes[i] != b'-') {
                    return Err(error());
                }
                bytes.iter().copied().filter(|&b| b != b'-').collect()
            }
            32 => trimmed.as_bytes().to_vec(),
            _ => return Err(error()),
        };
        if hex.len() != 32 {
            return Err(error());
        }
        let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
        let mut out = [0u8; 16];
        for (i, pair) in hex.chunks_exact(2).enumerate() {
            out[i] = (digit(pair[0]).ok_or_else(error)? << 4) | digit(pair[1]).ok_or_else(error)?;
        }
        Ok(Self(out))
    }
}

/// Maps read ids to read-table rows. Build it with
/// [`Reader::build_index`](crate::Reader::build_index).
#[derive(Clone, Debug, Default)]
pub struct Index {
    rows: HashMap<ReadId, u64>,
}

impl Index {
    pub(crate) fn build<M: ConcurrencyMode>(
        reads: ReadTableIter<M>,
    ) -> Result<Self, TableAccessError> {
        let mut rows = HashMap::new();
        for (row, result) in reads.enumerate() {
            let record = result?;
            let id = record.read_id().map_err(TableAccessError::from)?;
            rows.insert(ReadId(*id.as_bytes()), row as u64);
        }
        Ok(Self { rows })
    }

    /// Returns the read-table row of `id`, if present.
    pub fn get(&self, id: &ReadId) -> Option<u64> {
        self.rows.get(id).copied()
    }

    /// Returns the number of indexed reads.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Returns whether the index is empty.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

/// Reads matching a set of ids, yielded in file order (ADR 0001 section 7).
///
/// File order means each record batch is decoded once. Ids that are not in
/// the file are available from [`Query::missing`].
pub struct Query<M: ConcurrencyMode> {
    reads: ReadTableIter<M>,
    rows: std::vec::IntoIter<u64>,
    missing: Vec<ReadId>,
}

impl<M: ConcurrencyMode> Query<M> {
    pub(crate) fn new(
        reads: ReadTableIter<M>,
        index: &Index,
        ids: impl IntoIterator<Item = ReadId>,
    ) -> Self {
        let mut rows = Vec::new();
        let mut missing = Vec::new();
        for id in ids {
            match index.get(&id) {
                Some(row) => rows.push(row),
                None => missing.push(id),
            }
        }
        rows.sort_unstable();
        rows.dedup();
        missing.sort_unstable();
        missing.dedup();
        Self {
            reads,
            rows: rows.into_iter(),
            missing,
        }
    }

    /// Returns the requested ids that are not in the file, sorted.
    pub fn missing(&self) -> &[ReadId] {
        &self.missing
    }
}

impl<M: ConcurrencyMode> Iterator for Query<M> {
    type Item = Result<Record<M>, TableAccessError>;

    fn next(&mut self) -> Option<Self::Item> {
        let row = self.rows.next()?;
        Some(self.reads.record_at(FileRowIndex::new(row)))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.rows.size_hint()
    }
}
