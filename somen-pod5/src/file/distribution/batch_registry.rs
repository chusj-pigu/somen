// standard

// third party

// local
use crate::{
    file::{
        Pod5,
        distribution::{
        },
        pod5::Pod5Contract,
        table::{
            internal::{
                ReadTableContract,
                RunInfoTableContract,
                SignalTableContract,
            },
            ReadTable,
            RunInfoTable,
            SignalTable,
        }
    },
    io::{
        reader::{
            BatchRefOf,
            ConcurrencyMode,
            ErrorRefOf,
            InitialBatchRef,
        },
        mmap::ByteRange,
    },
    record::batch::{
        BatchIndex,
        BatchResult,
        internal::{
            RunInfoColumns,
            ReadColumns,
            SignalColumns,
            BatchColumns
        },
    },
};
use crate::file::table::BatchProvider;

/// todo
pub(crate) struct BatchRegistry<M: ConcurrencyMode> {
    pod5: M::RefCounted<Pod5<M>>,
}

impl<M: ConcurrencyMode> BatchRegistry<M> {
    /// Creates a registry that can decode any table batch repeatedly.
    ///
    /// Public table access is not bounded by a precomputed number of calls, so
    /// this registry deliberately does not consume `BatchRefTracker` budgets.
    /// The trackers remain available for future bounded streaming caches.
    pub(crate) fn new(pod5: M::RefCounted<Pod5<M>>) -> Self {
        let run_info_table = pod5.run_info_table().get_ipc_reader();
        let read_table = pod5.read_table().get_ipc_reader();
        let signal_table = pod5.signal_table().get_ipc_reader();
        
        for index in pod5.hint_lookahead().bounded_initial_batch_indexes(run_info_table.num_batches()) {
            let range = run_info_table.get_batch_range(index);
            pod5.mmap().will_need(range);
        }
        for index in pod5.hint_lookahead().bounded_initial_batch_indexes(read_table.num_batches()) {
            let range = read_table.get_batch_range(index);
            pod5.mmap().will_need(range);
        }
        for index in pod5.hint_lookahead().bounded_initial_batch_indexes(signal_table.num_batches()) {
            let range = signal_table.get_batch_range(index);
            pod5.mmap().will_need(range);
        }

        Self { pod5 }
    }

    /// todo
    fn get_batch<C: BatchColumns, P: BatchProvider<M, C>>(
        &self,
        index: BatchIndex,
        batch_provider: &P,
    ) -> Result<BatchRefOf<M, C>, ErrorRefOf<M, C>> {
        let shared = <BatchRefOf<M, C> as InitialBatchRef<C>>::share(batch_provider.get_batch(index));
        let batch_ref = <BatchRefOf<M, C> as InitialBatchRef<C>>::from_shared(shared)?;
        if let Some(next_index) = self.pod5.hint_lookahead().checked_next_batch_index(index, batch_provider.num_batches()) {
            let range = batch_provider.get_batch_byte_range(next_index);
            self.pod5.mmap().will_need(range);
        }
        Ok(batch_ref)
    }

    /// todo
    pub(crate) fn get_run_info_batch(&self, index: BatchIndex) -> Result<BatchRefOf<M, RunInfoColumns>, ErrorRefOf<M, RunInfoColumns>> {
        self.get_batch(
            index,
            self.pod5.run_info_table()
        )
    }

    /// todo
    pub(crate) fn get_read_batch(&self, index: BatchIndex) -> Result<BatchRefOf<M, ReadColumns>, ErrorRefOf<M, ReadColumns>> {
        self.get_batch(
            index,
            self.pod5.read_table(),
        )
    }

    /// todo
    pub(crate) fn get_signal_batch(&self, index: BatchIndex) -> Result<BatchRefOf<M, SignalColumns>, ErrorRefOf<M, SignalColumns>> {
        self.get_batch(
            index,
            self.pod5.signal_table(),
        )
    }
}
