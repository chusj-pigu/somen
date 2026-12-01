// third party
use arrow::array::{Array, ArrayRef, AsArray, Int16Array, LargeListArray};
use arrow::datatypes::Int16Type;
// local
use crate::file::schema::SchemaError;
use crate::file::{BatchRowIndex, IndexOutOfBounds};
use crate::record::batch::columns::arrays::FieldType;
use crate::record::batch::internal::arrays::{Indexable, TryFromArrayRef};

/// Thin wrapper around Arrow's [`LargeListArray`] of `int16` samples, the
/// uncompressed POD5 signal column.
///
/// This wrapper removes Arrow types from the public API while providing a
/// consistent indexing interface shared by the crate's array wrappers.
pub struct SignalListArray {
    /// The wrapped array.
    wrapped_array: LargeListArray,
    /// The downcasted sample values.
    data_array: Int16Array,
}

impl SignalListArray {
    /// Creates a new wrapper around an Arrow [`LargeListArray`] and its [`Int16Array`] values.
    #[inline]
    #[must_use]
    pub fn from_raw_parts(wrapped_array: LargeListArray, data_array: Int16Array) -> Self {
        Self {
            wrapped_array,
            data_array,
        }
    }

    /// Consumes the wrapper and returns the underlying Arrow arrays.
    #[inline]
    #[must_use]
    pub fn to_raw_parts(self) -> (LargeListArray, Int16Array) {
        (self.wrapped_array, self.data_array)
    }
}

impl TryFromArrayRef for SignalListArray {
    #[inline]
    fn try_from_array_ref(array_ref: &ArrayRef) -> Result<Self, SchemaError> {
        FieldType::LargeList.validate(array_ref.data_type())?;
        let array = array_ref.as_list::<i64>().clone();
        let data = array.values().as_primitive::<Int16Type>().clone();
        Ok(Self::from_raw_parts(array, data))
    }
}

impl Indexable for SignalListArray {
    type Value<'a> = &'a [i16];

    fn index(&self, index: BatchRowIndex) -> Result<Option<&[i16]>, IndexOutOfBounds> {
        let array = &self.wrapped_array;
        let index: usize = index.into();

        if index >= array.len() {
            return Err(IndexOutOfBounds::from(index));
        }

        if array.is_null(index) {
            return Ok(None);
        }

        // Arrow validated the offsets against the child length when the
        // record batch was decoded, so this range is in bounds.
        let offsets = array.value_offsets();
        let start = usize::try_from(offsets[index]).expect("validated non-negative offset");
        let end = usize::try_from(offsets[index + 1]).expect("validated non-negative offset");
        Ok(Some(&self.data_array.values()[start..end]))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use arrow::array::LargeListArray;

    use super::*;

    #[test]
    fn indexes_large_list_rows() {
        let list = LargeListArray::from_iter_primitive::<Int16Type, _, _>([
            Some(vec![Some(1), Some(-2)]),
            None,
            Some(vec![]),
            Some(vec![Some(i16::MAX)]),
        ]);
        let array = SignalListArray::try_from_array_ref(&(Arc::new(list) as ArrayRef)).unwrap();
        let row = |i: u32| array.index(BatchRowIndex::from(i));
        assert_eq!(row(0).unwrap(), Some(&[1, -2][..]));
        assert_eq!(row(1).unwrap(), None);
        assert_eq!(row(2).unwrap(), Some(&[][..]));
        assert_eq!(row(3).unwrap(), Some(&[i16::MAX][..]));
        assert!(row(4).is_err());
    }

    #[test]
    fn rejects_32_bit_lists() {
        let list =
            arrow::array::ListArray::from_iter_primitive::<Int16Type, _, _>([Some(vec![Some(1)])]);
        assert!(SignalListArray::try_from_array_ref(&(Arc::new(list) as ArrayRef)).is_err());
    }
}
