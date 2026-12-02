//! Opens the real POD5 fixtures through the public `Builder`.
//!
//! Expected values come from `tests/fixtures/expected.json`, produced by the
//! reference pod5 implementation. File bytes are never compared because pod5
//! embeds a random file identifier on every write.

use std::path::{Path, PathBuf};

use somen_pod5::{
    file::ContainerError,
    io::reader::{Builder, OpenError},
};

const FIXTURES: [&str; 2] = ["real-vbz.pod5", "real-uncompressed.pod5"];

// From tests/fixtures/expected.json; identical for both fixtures.
const RUN_INFO: (usize, u64) = (2, 2);
const READ: (usize, u64) = (3, 7);
const SIGNAL: (usize, u64) = (4, 13);

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn scratch_copy(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("somen-pod5-reader-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn opens_real_fixtures_in_both_modes() {
    for name in FIXTURES {
        let local = Builder::default().build_from_path(fixture(name)).unwrap();
        assert_eq!(local.pod5_version(), "0.3.36");
        assert_eq!(local.file_identifier().len(), 36);
        assert!(!local.software().is_empty());
        assert_eq!(
            (
                local.run_info_table().num_batches(),
                local.run_info_table().num_rows()
            ),
            RUN_INFO
        );
        assert_eq!(
            (
                local.read_table().num_batches(),
                local.read_table().num_rows()
            ),
            READ
        );
        assert_eq!(
            (
                local.signal_table().num_batches(),
                local.signal_table().num_rows()
            ),
            SIGNAL
        );

        let concurrent = Builder::default()
            .concurrent()
            .build_from_path(fixture(name))
            .unwrap();
        assert_eq!(concurrent.file_identifier(), local.file_identifier());
        assert_eq!(concurrent.read_table().num_rows(), READ.1);
        std::thread::scope(|scope| {
            scope.spawn(|| assert_eq!(concurrent.signal_table().num_rows(), SIGNAL.1));
        });
    }
}

#[test]
fn missing_file_is_an_io_error() {
    let error = Builder::default().build_from_path(fixture("does-not-exist.pod5"));
    assert!(matches!(error, Err(OpenError::Io(_))));
}

#[test]
fn truncated_and_corrupt_files_return_errors() {
    let bytes = std::fs::read(fixture(FIXTURES[0])).unwrap();
    for len in [0, 1, 23, 24, bytes.len() / 2, bytes.len() - 1] {
        let path = scratch_copy(&format!("truncated-{len}.pod5"), &bytes[..len]);
        assert!(
            matches!(
                Builder::default().build_from_path(&path),
                Err(OpenError::Container(_))
            ),
            "truncation to {len} bytes"
        );
    }

    let mut corrupt = bytes.clone();
    corrupt[0] ^= 0xff;
    let path = scratch_copy("bad-signature.pod5", &corrupt);
    assert!(matches!(
        Builder::default().build_from_path(&path),
        Err(OpenError::Container(ContainerError::BadSignature))
    ));

    // Corrupt the start of the first embedded table ("ARROW1" magic).
    let mut corrupt = bytes;
    corrupt[24] ^= 0xff;
    let path = scratch_copy("bad-table.pod5", &corrupt);
    assert!(matches!(
        Builder::default().build_from_path(&path),
        Err(OpenError::Table { .. })
    ));
}

#[cfg(feature = "backend")]
#[test]
fn every_batch_decodes_with_expected_row_counts() {
    use somen_pod5::{
        file::{
            backend::Pod5Contract,
            table::backend::{ReadTableContract, RunInfoTableContract, SignalTableContract},
        },
        record::batch::BatchIndex,
    };

    fn rows<T>(count: usize, get: impl Fn(BatchIndex) -> T, len: impl Fn(&T) -> usize) -> u64 {
        (0..count as u32)
            .map(|i| len(&get(BatchIndex::new(i))) as u64)
            .sum()
    }

    for name in FIXTURES {
        let reader = Builder::default().build_from_path(fixture(name)).unwrap();
        let pod5 = reader.pod5();
        let run_info = pod5.run_info_table();
        let read = pod5.read_table();
        let signal = pod5.signal_table();
        assert_eq!(
            rows(
                run_info.num_batches(),
                |i| RunInfoTableContract::get_batch(run_info, i).unwrap(),
                |b| b.as_record_batch().num_rows()
            ),
            RUN_INFO.1
        );
        assert_eq!(
            rows(
                read.num_batches(),
                |i| ReadTableContract::get_batch(read, i).unwrap(),
                |b| b.as_record_batch().num_rows()
            ),
            READ.1
        );
        assert_eq!(
            rows(
                signal.num_batches(),
                |i| SignalTableContract::get_batch(signal, i).unwrap(),
                |b| b.as_record_batch().num_rows()
            ),
            SIGNAL.1
        );
        assert!(ReadTableContract::get_batch(read, BatchIndex::new(READ.0 as u32)).is_err());
    }
}

#[cfg(feature = "backend")]
#[test]
fn table_records_iterate_and_preserve_real_fixture_relationships() {
    use somen_pod5::{
        file::{
            FileRowIndex,
            backend::Pod5Contract,
            table::{
                TableAccessError,
                backend::{ReadTableContract, RunInfoTableContract, SignalTableContract},
            },
        },
        record::contracts::{ReadRecordContract, RunInfoRecordContract, SignalRecordContract},
    };

    macro_rules! assert_tables {
        ($reader:expr) => {{
            let pod5 = $reader.pod5();
            let read_table = pod5.read_table();
            let run_info_table = pod5.run_info_table();
            let signal_table = pod5.signal_table();

            let reads: Vec<_> = ReadTableContract::iter(read_table)
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert_eq!(reads.len(), READ.1 as usize);
            assert_eq!(reads[0].read_number().unwrap(), 100);
            assert_eq!(reads[0].channel().unwrap(), 1);
            assert_eq!(reads[0].well().unwrap(), 1);
            assert_eq!(reads[1].signal_row_indexes().unwrap().len(), 2);
            assert_eq!(reads[5].signal_row_indexes().unwrap().len(), 4);

            let indexed_read = ReadTableContract::record(read_table, FileRowIndex::new(6)).unwrap();
            assert_eq!(indexed_read.read_number().unwrap(), 106);
            assert!(matches!(
                ReadTableContract::record(read_table, FileRowIndex::new(u64::MAX)),
                Err(TableAccessError::RowOutOfBounds(_))
            ));

            let signal_rows: Vec<_> = SignalTableContract::iter(signal_table)
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert_eq!(signal_rows.len(), SIGNAL.1 as usize);
            assert_eq!(signal_rows[0].samples().unwrap(), 4);
            let multi_segment = &reads[5];
            for &row in multi_segment.signal_row_indexes().unwrap() {
                let signal =
                    SignalTableContract::record(signal_table, FileRowIndex::new(row)).unwrap();
                assert_eq!(signal.read_id().unwrap(), multi_segment.read_id().unwrap());
            }

            let run_infos: Vec<_> = RunInfoTableContract::iter(run_info_table)
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert_eq!(run_infos.len(), RUN_INFO.1 as usize);
            for run_info in &run_infos {
                let acquisition_id = run_info.acquisition_id().unwrap().to_owned();
                let run_reads: Vec<_> =
                    run_info.reads().unwrap().collect::<Result<_, _>>().unwrap();
                assert!(!run_reads.is_empty());
                assert!(
                    run_reads
                        .iter()
                        .all(|read| read.run_info().unwrap() == acquisition_id)
                );
                let mut buffers = run_info.signal_buffers().unwrap();
                assert!(buffers.next().is_some());
            }
        }};
    }

    for name in FIXTURES {
        let local = Builder::default().build_from_path(fixture(name)).unwrap();
        assert_tables!(local);

        let concurrent = Builder::default()
            .concurrent()
            .build_from_path(fixture(name))
            .unwrap();
        assert_tables!(concurrent);
    }
}

#[cfg(feature = "backend")]
#[test]
fn signal_rows_decode_on_demand_and_match_uncompressed_fixture() {
    use somen_pod5::{
        file::{backend::Pod5Contract, table::backend::SignalTableContract},
        record::contracts::SignalRecordContract,
    };

    fn rows(name: &str) -> Vec<Vec<i16>> {
        let reader = Builder::default().build_from_path(fixture(name)).unwrap();
        SignalTableContract::iter(reader.pod5().signal_table())
            .unwrap()
            .map(|row| {
                let row = row.unwrap();
                let signal = row.signal().unwrap().to_vec();
                assert_eq!(signal.len(), row.samples().unwrap() as usize);
                signal
            })
            .collect()
    }

    let compressed = rows("real-vbz.pod5");
    assert_eq!(compressed.len(), SIGNAL.1 as usize);
    assert_eq!(compressed, rows("real-uncompressed.pod5"));
}
