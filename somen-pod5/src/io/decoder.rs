use std::{
    error::Error,
    fmt::{self, Debug, Display, Formatter},
    sync::{Arc, Mutex},
};

use crate::{
    io::{reader::ConcurrencyMode, vendor::decode_with_count},
    record::{
        SignalBuffer, SignalData, SignalError, SignalRecord,
        batch::internal::SignalColumns,
        internal::contracts::SignalRecordContract,
        types::{LargeData, Uuid},
    },
};

type Task<M> = SignalRecord<<M as ConcurrencyMode>::InitialReferenceModel<SignalColumns>>;

/// Errors returned while resolving a read's signal buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecoderError {
    /// One or more signal records could not be decoded or validated.
    SignalRecords(Arc<Vec<SignalError>>),

    /// No queued signal order matched the requested read ID.
    ReadIdNotFound([u8; 16]),
}

impl Display for DecoderError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::SignalRecords(errors) => {
                write!(f, "signal-record errors: ")?;

                for error in errors.iter() {
                    write!(f, "{error:?}")?;
                }

                Ok(())
            }
            Self::ReadIdNotFound(id) => write!(f, "invalid ID: {}", Uuid::from_bytes(id)),
        }
    }
}

impl Error for DecoderError {}

/// All signal records needed to assemble one read's signal buffer.
pub(crate) struct Order<M: ConcurrencyMode> {
    uuid: [u8; 16],
    data: Vec<Box<Task<M>>>,
}

impl<M: ConcurrencyMode> Order<M> {
    pub(crate) fn new(
        _signal_total: u64,
        uuid: Uuid,
        _task_count: usize,
        signal_records: impl Iterator<Item = Task<M>>,
    ) -> Option<Self> {
        let data = signal_records.map(Box::new).collect::<Vec<_>>();

        (!data.is_empty()).then_some(Self {
            uuid: uuid.to_bytes(),
            data,
        })
    }

    fn id_matches(&self, uuid: Uuid) -> bool {
        uuid == self.uuid
    }

    fn buffer_ready(&self) -> bool {
        self.data
            .iter()
            .all(|task| !matches!(task.data(), SignalData::Unset))
    }

    fn decompress(&mut self) {
        for task in &mut self.data {
            let data = match task.raw_signal() {
                Ok(LargeData::VBZ(bytes)) => decompress_task::<M>(task, bytes),
                Ok(LargeData::Raw(_)) => SignalData::Raw,
                Err(error) => SignalData::Error(error),
            };

            task.set_data(data);
        }
    }

    pub(crate) fn to_tasks(self) -> Vec<Box<Task<M>>> {
        self.data
    }
}

fn decompress_task<M: ConcurrencyMode>(task: &Task<M>, bytes: &[u8]) -> SignalData {
    let len = match task.samples() {
        Ok(len) => len as usize,
        Err(error) => return error.into(),
    };

    let data = match decode_with_count(bytes, len).map_err(SignalError::DecompressionError) {
        Ok(data) => data,
        Err(error) => return error.into(),
    };

    if data.len() != len {
        return SignalError::WrongSignalQuantity {
            expected: len,
            found: data.len(),
        }
        .into();
    }

    SignalData::DecompressedVBZ(data)
}

/// Coordinates signal decompression for a POD5 reader.
///
/// The previous implementation sent raw pointers to records and queue state to
/// detached worker threads. Those pointers could outlive their owners, and the
/// custom ring buffer had inconsistent producer and consumer indexes. Until
/// signal tasks have an owned, `Send` representation, decompression is kept
/// synchronous under a mutex. This preserves correctness for both local and
/// atomic reader modes without unsound `Send` implementations or busy waiting.
pub struct SignalDecoder<M: ConcurrencyMode> {
    orders: Mutex<Vec<Order<M>>>,
}

impl<M: ConcurrencyMode> SignalDecoder<M> {
    /// Creates a decoder.
    ///
    /// `worker_count` remains part of the constructor shape for the future
    /// owned-task worker pool, but is intentionally unused by the safe
    /// synchronous implementation.
    pub(crate) fn new(_worker_count: usize) -> Self {
        Self {
            orders: Mutex::new(Vec::new()),
        }
    }

    /// Decodes all compressed records in an order before making it observable.
    pub(crate) fn decompress(&self, mut order: Order<M>) {
        order.decompress();

        let mut orders = self
            .orders
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        orders.push(order);
    }

    /// Returns the completed signal buffer for `uuid`.
    pub(crate) fn get_buffer(
        &self,
        uuid: Uuid,
    ) -> Result<SignalBuffer<M::InitialReferenceModel<SignalColumns>>, DecoderError> {
        let mut orders = self
            .orders
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let index = orders
            .iter()
            .position(|order| order.id_matches(uuid))
            .ok_or(DecoderError::ReadIdNotFound(uuid.to_bytes()))?;

        if !orders[index].buffer_ready() {
            orders[index].decompress();
        }

        let order = orders.remove(index);

        // `Order::decompress` marks every task as raw, decoded, or an error
        // before this conversion. `SignalBuffer::try_from_order` then reports
        // record-level errors to the caller.
        SignalBuffer::<M::InitialReferenceModel<SignalColumns>>::try_from_order(order)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::reader::Local;

    #[test]
    fn empty_orders_are_not_queued() {
        let order = Order::<Local>::new(0, Uuid::from_bytes(&[0; 16]), 0, std::iter::empty());

        assert!(order.is_none());
    }

    #[test]
    fn unknown_read_id_is_reported_without_waiting() {
        let decoder = SignalDecoder::<Local>::new(0);
        let error = match decoder.get_buffer(Uuid::from_bytes(&[7; 16])) {
            Ok(_) => panic!("an empty decoder must not manufacture a signal buffer"),
            Err(error) => error,
        };

        assert_eq!(error, DecoderError::ReadIdNotFound([7; 16]));
    }
}
