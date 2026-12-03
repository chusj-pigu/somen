//! Read-id lookup: the POD5 analogue of a noodles index and `query`.

use std::collections::HashMap;

use crate::{
    file::{FileRowIndex, table::TableAccessError},
    io::reader::ConcurrencyMode,
    record::iter::ReadTableIter,
};

use super::Record;

pub use somen_core::{ParseReadIdError, ReadId};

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
